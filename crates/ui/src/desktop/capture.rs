//! The capture tool's three pieces: the selector over an output, the toolbar with its settings page, and the guide that stays
//! while a region is recorded (`CaptureTool.qml:657-1391`, `CaptureOptionRow.qml`, `CaptureOptions.qml`, `CaptureRegionMarker.qml`,
//! `RecordingRegion.qml`).
//!
//! Each is a face over a model that is not here. The owner keeps the region, the target, the preferences and the keyboard, reads
//! the pointer and the keys itself (a press on the selector starts a region, moves it or grabs a handle, which is geometry the owner
//! knows), and hands the face what to draw ([`CaptureOverlayView`], [`CaptureToolbarView`], [`CaptureGuideView`]). The toolbar's
//! buttons are the tree's own and report through [`CaptureToolbarActions`].
//!
//! - **Selector** ([`capture_overlay`]): fills one output. The frozen picture of the output, when the owner has one; the window shade over every output that is not the active one and over
//!   a window target, or four region shades round the selection (`captureRegionShade`); the selection's 1 px white border (inset
//!   4 px and 12 px round for a screen, 2 px round for a region); eight markers (corners 10 px round, edges 28 by 4) that turn to
//!   the accent over 100 ms while the pointer is on one, with a 2 px accent line along an edge handle; the size label, 28 px high,
//!   inside the border's top when the region is within 40 px of the output's top and 36 px above it otherwise; the highlight of a
//!   chosen window (the accent at 30 %, a 3 px accent edge, a 64 px icon and a two-line title); and the message line at 44 px.
//! - **Toolbar** ([`capture_toolbar`]): the compact page (three target buttons 80 px high, the mode pill, the shutter, the cursor and
//!   settings buttons) and the settings page (360 px wide), absolute at the places the card's growth leaves them, and cross-faded
//!   by [`CapturePages::progress`]. The owner animates the card's size and that number, because the card is a node of the host.
//! - **Guide** ([`capture_guide`]): the 20 % shade from under the bar, the white outline round the region, and the markers parked
//!   outside it.
//!
//! Shades, markers and the border are the tree's, drawn into the output's buffer; the owner repaints it as the region moves.

use freya::prelude::*;

use super::control::{ControlState, control_surface, control_switch, segment_rail};
use super::paint;
use super::popup::{ChromeDraw, popup_card};
use super::symbolic::symbolic_icon;
use super::tooltip::AnchorRect;
use crate::app_icon::app_icon;
use crate::component::ComponentName;
use crate::controls::press::use_press;
use crate::i18n_id;
use crate::motion::{Focusable, use_tween_curve};
use crate::style::desktop::{
    DESK_CAPTION, DESK_SMALL, DESK_TEXT, DESK_TEXT_MEDIUM, DESK_TEXT_STRONG, space,
};

/// The title of a highlighted window: 18 px, medium (`CaptureTool.qml:822-834`).
const TITLE: TextStyle = TextStyle {
    size: TextSize::Heading,
    ..DESK_TEXT_MEDIUM
};
use crate::style::*;
use crate::surface::{is_activation_key, over, use_tokens};
use crate::typography::TextStyle;

/// What the tool captures (`captureTarget`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureTarget {
    /// A rectangle the user draws.
    Region,
    /// A whole output.
    Screen,
    /// One window.
    Window,
}

/// Whether the tool takes a picture or records (`captureKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureKind {
    /// A still image.
    Screenshot,
    /// A video.
    Recording,
}

/// A rectangle in an output's own logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CaptureRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

impl CaptureRect {
    /// A rectangle of `x`, `y` and the size.
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// The compact toolbar's size (`CaptureTool.qml:1086-1088`).
pub const CAPTURE_COMPACT_WIDTH: f32 = 320.0;
pub const CAPTURE_COMPACT_HEIGHT: f32 = 176.0;
/// The toolbar with its settings page open is this wide.
pub const CAPTURE_EXPANDED_WIDTH: f32 = 360.0;
/// The toolbar's boxes (`CaptureTool.qml:1169-1319,1135-1158`): an icon button, a target button's height, the pill and its
/// buttons, the shutter and its disc, and the row they sit in.
const BUTTON: f32 = 36.0;
/// The close button's side (`CaptureTool.qml:1139-1140`).
const CLOSE_SIDE: f32 = 32.0;
/// The size label's height (`CaptureTool.qml:972-988`).
const LABEL_HEIGHT: f32 = 28.0;
/// A choice's label: 12 px text at the desktop's line height.
const CHOICE_LABEL: f32 = 14.52;
const TARGET_HEIGHT: f32 = 80.0;
const PILL_WIDTH: f32 = 76.0;
const PILL_HEIGHT: f32 = 32.0;
const MODE_WIDTH: f32 = 35.0;
const MODE_HEIGHT: f32 = 26.0;
const SHUTTER: f32 = 48.0;
const SHUTTER_DISC: f32 = 34.0;
const CONTROLS_HEIGHT: f32 = 48.0;
const COMPACT_PAGE_WIDTH: f32 = 288.0;
const COMPACT_PAGE_HEIGHT: f32 = 144.0;
/// The width the settings page's controls have: the card less its 16 px each side and the 14 px a scroll bar keeps.
const OPTIONS_WIDTH: f32 = CAPTURE_EXPANDED_WIDTH - 32.0 - 14.0;
/// A corner marker's size, and the long and short sides of an edge marker (`CaptureRegionMarker.qml:3-10`).
const MARKER_CORNER: f32 = 10.0;
const MARKER_LONG: f32 = 28.0;
const MARKER_SHORT: f32 = 4.0;
/// A handle's hit area (`CaptureTool.qml:910-918`), which is also what the edge line spans less.
pub const CAPTURE_HANDLE_HIT: f32 = 32.0;
/// The compact page's inset in the card (`CaptureTool.qml:1159-1166`).
const PAGE_INSET: f32 = 16.0;
/// How far a page slides while the pages swap (`settingsProgress * 12`).
const PAGE_SLIDE: f32 = 12.0;
/// The toolbar's page is laid out 1 px short of the card's edge because the card's fill starts 1 px inside it.
const EDGE: f32 = 1.0;

/// The window a window target has chosen, already cut to the output.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureWindowView {
    /// Where it is on the output.
    pub rect: CaptureRect,
    /// Its title, or its application's name.
    pub title: String,
    /// The icon name of its application.
    pub icon: String,
}

/// What the selector draws on one output.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureOverlayView {
    /// The output's size.
    pub size: (f32, f32),
    /// Whether this is the output the toolbar is on: only that one has a selection.
    pub active: bool,
    /// The target.
    pub target: CaptureTarget,
    /// The region, on the active output.
    pub region: CaptureRect,
    /// The chosen window, for the window target.
    pub window: Option<CaptureWindowView>,
    /// The room at the top of the output that the shade leaves clear: the bar's 32 px on the output that has it, where the QML's
    /// bar stays undimmed over the shade on a glass renderer. 0 for none.
    pub top: f32,
    /// The line at the top, or empty (`message`).
    pub message: String,
    /// The handle the pointer is on or holds, in the order `Handle::ALL` of the capture plugin lists them: the four corners (top
    /// left, top right, bottom left, bottom right), then the top and bottom edges, then the left and right ones.
    pub handle: Option<usize>,
    /// The frozen picture of the output, a file the capture worker wrote when the selector opened, drawn under the shades so the
    /// desktop stands still while a region is chosen (`CaptureTool.qml:686-699`). `None` shows the live desktop.
    pub picture: Option<std::path::PathBuf>,
}

/// The selector over one output.
pub fn capture_overlay(view: CaptureOverlayView) -> CaptureOverlay {
    CaptureOverlay { view }
}

/// See [`capture_overlay`].
#[derive(PartialEq)]
pub struct CaptureOverlay {
    view: CaptureOverlayView,
}

/// A box at `rect`, in its parent's coordinates.
fn at(rect_: CaptureRect) -> Rect {
    rect()
        .position(Position::new_absolute().top(rect_.y).left(rect_.x))
        .width(Size::px(rect_.width.max(0.0)))
        .height(Size::px(rect_.height.max(0.0)))
}

/// The colour a marker has `amount` of the way from the text colour to the accent: the accent over it at that share.
fn mix(from: Color, to: Color, amount: f32) -> Color {
    over(to.with_af32(amount), from)
}

/// One marker of the border, with the line along its edge for an edge handle.
#[derive(PartialEq)]
struct Marker {
    /// Where the handle sits on the border, as a fraction of its width and height (0, .5 or 1 on each axis).
    fx: f32,
    fy: f32,
    /// The selection's size, for the handle's place and the line's length.
    border: CaptureRect,
    active: bool,
}

impl Component for Marker {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let ms = DeskMotion::CaptureMarker.duration(&tokens);
        let amount = use_tween_curve(
            if self.active { 1.0 } else { 0.0 },
            ms,
            DeskMotion::CaptureMarker.curve(),
        );
        let horizontal_edge = self.fx == 0.5;
        let vertical_edge = self.fy == 0.5;
        let corner = !horizontal_edge && !vertical_edge;
        let (width, height) = if corner {
            (MARKER_CORNER, MARKER_CORNER)
        } else if horizontal_edge {
            (MARKER_LONG, MARKER_SHORT)
        } else {
            (MARKER_SHORT, MARKER_LONG)
        };
        let ink = DeskPaint::Text.color(&tokens);
        let accent = DeskPaint::Accent.color(&tokens);
        let fill_colour = mix(ink, accent, amount);
        let centre = (
            self.border.x + self.fx * self.border.width,
            self.border.y + self.fy * self.border.height,
        );
        let marker = at(CaptureRect::new(
            centre.0 - width / 2.0,
            centre.1 - height / 2.0,
            width,
            height,
        ))
        .tw(
            &tokens,
            &[
                rounded(if corner { Radius::Pill } else { Radius::Mark }),
                fill(fill_colour),
            ],
        )
        .maybe(corner, |marker| {
            marker.tw(
                &tokens,
                &[border(Line::Edge(paint(DeskPaint::CaptureMarkerRing)))],
            )
        });
        // The edge handles' hit target covers the whole line: the line shows while it is on one.
        let line = (!corner && amount > 0.0).then(|| {
            let length = if horizontal_edge {
                (self.border.width - CAPTURE_HANDLE_HIT).max(0.0)
            } else {
                (self.border.height - CAPTURE_HANDLE_HIT).max(0.0)
            };
            let (w, h) = if horizontal_edge {
                (length, 2.0)
            } else {
                (2.0, length)
            };
            at(CaptureRect::new(
                centre.0 - w / 2.0,
                centre.1 - h / 2.0,
                w,
                h,
            ))
            .tw(&tokens, &[bg(paint(DeskPaint::Accent))])
            .opacity(amount)
        });
        rect().child(marker).maybe_child(line)
    }
}

impl Component for CaptureOverlay {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = &self.view;
        let (width, height) = view.size;
        let sel = view.region;
        let region_target = view.active && view.target == CaptureTarget::Region;
        let shade =
            |paint_: DeskPaint, area: CaptureRect| at(area).tw(&tokens, &[bg(paint(paint_))]);

        // The window shade covers an output that is not the active one, and every output for a window target.
        let window_shade = (!view.active || view.target == CaptureTarget::Window).then(|| {
            shade(
                DeskPaint::CaptureWindowShade,
                CaptureRect::new(0.0, view.top, width, (height - view.top).max(0.0)),
            )
        });
        // Four rectangles round the selection: the bar's strip and the dock's are dimmed with the rest.
        let region_shades = region_target.then(|| {
            [
                CaptureRect::new(0.0, view.top, width, (sel.y - view.top).max(0.0)),
                CaptureRect::new(0.0, sel.y, sel.x, sel.height),
                CaptureRect::new(
                    sel.x + sel.width,
                    sel.y,
                    width - (sel.x + sel.width),
                    sel.height,
                ),
                CaptureRect::new(
                    0.0,
                    sel.y + sel.height,
                    width,
                    height - (sel.y + sel.height),
                ),
            ]
            .map(|area| shade(DeskPaint::CaptureRegionShade, area).into_element())
        });

        // The chosen window: the accent at 30 %, a 3 px accent edge, its icon over its title.
        let highlight = (view.target == CaptureTarget::Window)
            .then_some(view.window.as_ref())
            .flatten()
            .map(|window| {
                let inner = (window.rect.width - 32.0).clamp(0.0, 360.0);
                at(window.rect)
                    .component("CaptureWindowHighlight")
                    .tw(
                        &tokens,
                        &[
                            rounded(Radius::Inner),
                            bg(paint(DeskPaint::CaptureHighlight)),
                            border(Line::Stroke(Dim::CaptureEdge, paint(DeskPaint::Accent))),
                            flex_col(),
                            items(Align::Center),
                            justify(Align::Center),
                            gap(S3),
                        ],
                    )
                    .child(app_icon(window.icon.clone(), IconSize::AppLarge))
                    .child(
                        rect().width(Size::px(inner)).child(
                            TITLE
                                .label_filled(
                                    &tokens,
                                    window.title.clone(),
                                    DeskPaint::CaptureInk.color(&tokens),
                                )
                                .max_lines(2)
                                .text_align(TextAlign::Center)
                                .text_overflow(TextOverflow::Ellipsis),
                        ),
                    )
            });

        // The selection's border and what hangs on it.
        let show_border = view.active && view.target != CaptureTarget::Window;
        let screen = view.target == CaptureTarget::Screen;
        let border_rect = if screen {
            CaptureRect::new(4.0, 4.0, (width - 8.0).max(0.0), (height - 8.0).max(0.0))
        } else {
            sel
        };
        let frame = show_border.then(|| {
            at(border_rect).component("CaptureSelection").tw(
                &tokens,
                &[
                    rounded(if screen {
                        Radius::Control
                    } else {
                        Radius::Mark
                    }),
                    border(Line::Edge(paint(DeskPaint::CaptureInk))),
                ],
            )
        });
        let markers = region_target.then(|| {
            let handles: [(f32, f32); 8] = [
                (0.0, 0.0),
                (1.0, 0.0),
                (0.0, 1.0),
                (1.0, 1.0),
                (0.5, 0.0),
                (0.5, 1.0),
                (0.0, 0.5),
                (1.0, 0.5),
            ];
            handles
                .into_iter()
                .enumerate()
                .map(|(index, (fx, fy))| {
                    rect()
                        .key(index)
                        .child(Marker {
                            fx,
                            fy,
                            border: border_rect,
                            active: view.handle == Some(index),
                        })
                        .into_element()
                })
                .collect::<Vec<_>>()
        });
        // The size label sits on the top edge, centred; inside it when the region is near the output's top.
        let label = region_target.then(|| {
            let offset = if sel.y < 40.0 { 12.0 } else { -36.0 };
            at(CaptureRect::new(
                sel.x,
                sel.y + offset,
                sel.width,
                LABEL_HEIGHT,
            ))
            .tw(&tokens, &[flex_row(), justify(Align::Center)])
            .child(
                rect()
                    .component("CaptureSizeLabel")
                    .height(Size::px(LABEL_HEIGHT))
                    .tw(
                        &tokens,
                        &[
                            flex_row(),
                            items(Align::Center),
                            px(S3),
                            rounded(Radius::Control),
                            bg(paint(DeskPaint::Popup)),
                        ],
                    )
                    .child(
                        DESK_SMALL
                            .label_filled(
                                &tokens,
                                crate::tr!(
                                    "ui-capture-size",
                                    width = sel.width.round() as i64,
                                    height = sel.height.round() as i64
                                ),
                                DeskPaint::CaptureInk.color(&tokens),
                            )
                            .max_lines(1),
                    ),
            )
        });
        // The message line: 44 px down (`barHeight + padding`), 640 px wide at most.
        let message = (view.active && !view.message.is_empty()).then(|| {
            let line = (width - 32.0).clamp(0.0, 640.0);
            at(CaptureRect::new(0.0, 44.0, width, 0.0))
                .height(Size::auto())
                .tw(&tokens, &[flex_row(), justify(Align::Center)])
                .child(
                    rect().width(Size::px(line)).child(
                        DESK_SMALL
                            .paragraph_filled(
                                &tokens,
                                view.message.clone(),
                                DeskPaint::Text.color(&tokens),
                            )
                            .text_align(TextAlign::Center),
                    ),
                )
        });

        // The picture fills the output; the shades and the rest are drawn over it. Each opening makes a new file, so the decoded
        // picture of a whole output goes as soon as the selector does and is not kept for the cache's hour. The file is read on a
        // worker, so the first frame has no picture in it: the host that shows this card keeps it invisible until the picture has landed
        // (`EmbedRoot::is_whole`), so the user never sees the shades over the live desktop. The placeholder is empty, and a file that
        // cannot be read leaves the shades alone, with no error line.
        let picture = view.picture.clone().map(|path| {
            ImageViewer::new(path)
                .asset_age(AssetAge::zero())
                .loading_placeholder(rect().into_element())
                .error_renderer(|_: String| rect().into_element())
                .width(Size::px(width))
                .height(Size::px(height))
                .aspect_ratio(AspectRatio::None)
        });
        rect()
            .component("CaptureOverlay")
            .expanded()
            .maybe_child(picture)
            .maybe_child(window_shade)
            .children(region_shades.into_iter().flatten())
            .maybe_child(highlight)
            .maybe_child(frame)
            .children(markers.into_iter().flatten())
            .maybe_child(label)
            .maybe_child(message)
    }
}

/// What the guide of a recording draws on one output.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureGuideView {
    /// The output's size.
    pub size: (f32, f32),
    /// The recorded region on this output, as it is in the output's own pixels (it may pass its edges). A size of zero is an output the
    /// region is not on: it gets the shade alone.
    pub region: CaptureRect,
}

/// The guide that stays up while a region is recorded: a thin shade that leaves the bar clear, an outline round the region and
/// the markers parked outside it (`RecordingRegion.qml`). It takes no input; the host gives it none.
pub fn capture_guide(view: CaptureGuideView) -> CaptureGuide {
    CaptureGuide { view }
}

/// See [`capture_guide`].
#[derive(PartialEq)]
pub struct CaptureGuide {
    view: CaptureGuideView,
}

impl Component for CaptureGuide {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let (width, height) = self.view.size;
        let sel = self.view.region;
        let bar = Dim::Box8.px();
        let shade =
            |area: CaptureRect| at(area).tw(&tokens, &[bg(paint(DeskPaint::RecordingShade))]);
        // The shade starts under the bar, so the bar and its indicator stay clear.
        let top = sel.y.max(bar);
        let rects = [
            CaptureRect::new(0.0, bar, width, (sel.y - bar).max(0.0)),
            CaptureRect::new(
                0.0,
                top,
                sel.x.max(0.0),
                (sel.y + sel.height - top).max(0.0),
            ),
            CaptureRect::new(
                sel.x + sel.width,
                top,
                (width - (sel.x + sel.width)).max(0.0),
                (sel.y + sel.height - top).max(0.0),
            ),
            CaptureRect::new(
                0.0,
                (sel.y + sel.height).max(bar),
                width,
                (height - (sel.y + sel.height)).max(0.0),
            ),
        ];
        // The outline is 1 px outside the region, so the recording never has it in the picture.
        let outline = CaptureRect::new(sel.x - 1.0, sel.y - 1.0, sel.width + 2.0, sel.height + 2.0);
        let frame = at(outline).tw(
            &tokens,
            &[
                rounded(Radius::Mark),
                border(Line::Edge(paint(DeskPaint::CaptureInk))),
            ],
        );
        let handles: [(f32, f32); 8] = [
            (0.0, 0.0),
            (1.0, 0.0),
            (0.0, 1.0),
            (1.0, 1.0),
            (0.5, 0.0),
            (0.5, 1.0),
            (0.0, 0.5),
            (1.0, 0.5),
        ];
        // The markers sit just outside the recorded crop: their inner edge on the outline.
        let parked = handles.into_iter().enumerate().map(|(index, (fx, fy))| {
            let horizontal_edge = fx == 0.5;
            let vertical_edge = fy == 0.5;
            let (w_, h_) = if !horizontal_edge && !vertical_edge {
                (MARKER_CORNER, MARKER_CORNER)
            } else if horizontal_edge {
                (MARKER_LONG, MARKER_SHORT)
            } else {
                (MARKER_SHORT, MARKER_LONG)
            };
            let cx = outline.x + fx * outline.width;
            let cy = outline.y + fy * outline.height;
            let x = match fx {
                v if v == 0.0 => cx - w_,
                v if v == 1.0 => cx,
                _ => cx - w_ / 2.0,
            };
            let y = match fy {
                v if v == 0.0 => cy - h_,
                v if v == 1.0 => cy,
                _ => cy - h_ / 2.0,
            };
            at(CaptureRect::new(x, y, w_, h_))
                .key(index)
                .tw(
                    &tokens,
                    &[
                        rounded(if !horizontal_edge && !vertical_edge {
                            Radius::Pill
                        } else {
                            Radius::Mark
                        }),
                        bg(paint(DeskPaint::Text)),
                    ],
                )
                .into_element()
        });
        // An output the region is not on has the shade and nothing else.
        let on_output = sel.width > 0.0 && sel.height > 0.0;
        rect()
            .component("CaptureGuide")
            .expanded()
            .children(rects.into_iter().map(|area| shade(area).into_element()))
            .maybe_child(on_output.then_some(frame))
            .children(
                on_output
                    .then(|| parked.collect::<Vec<_>>())
                    .into_iter()
                    .flatten(),
            )
    }
}

/// Everything the toolbar's settings page shows: the preferences as the text `Options::get` writes them.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureOptionsView {
    /// Whether the page is a recording's.
    pub video: bool,
    /// Whether the system can record sound.
    pub audio_available: bool,
    /// `none`, `system`, `microphone` or `both`.
    pub audio: String,
    /// Whether the pointer is in the picture.
    pub cursor: bool,
    /// Whether a screenshot is also put on the clipboard.
    pub copy: bool,
    /// The start delay in seconds: `0`, `3`, `5` or `10`.
    pub delay: String,
    /// `png` or `jpeg`.
    pub format: String,
    /// `compact`, `balanced` or `high`.
    pub quality: String,
    /// The folder pictures go in, or empty for the default.
    pub directory: String,
    /// The frame rate: `15`, `30` or `60`.
    pub fps: String,
    /// The height limit: `720`, `1080`, `1440`, `2160` or `0`.
    pub max_height: String,
    /// `auto` or `cpu`.
    pub encoder: String,
    /// Whether Advanced is open.
    pub advanced: bool,
}

impl Default for CaptureOptionsView {
    /// The preferences a first run has (`CaptureTool.qml:78-95`): a screenshot, PNG, the clipboard on, no delay.
    fn default() -> Self {
        Self {
            video: false,
            audio_available: false,
            audio: "none".to_owned(),
            cursor: false,
            copy: true,
            delay: "0".to_owned(),
            format: "png".to_owned(),
            quality: "balanced".to_owned(),
            directory: String::new(),
            fps: "30".to_owned(),
            max_height: "1080".to_owned(),
            encoder: "auto".to_owned(),
            advanced: false,
        }
    }
}

/// The settings page's height for `options` (`CaptureOptions.implicitHeight`): its rows and the 12 px between them, and the 16 px of
/// padding round them. The owner clamps it to what the output leaves.
pub fn capture_settings_height(options: &CaptureOptionsView) -> f32 {
    let video = options.video;
    // A choice is its label over a 36 px rail, 8 px apart.
    let choice = CHOICE_LABEL + 8.0 + BUTTON;
    let mut rows = vec![BUTTON];
    // The switches: the two sounds of a recording at 56, the pointer and, for a screenshot, the clipboard at 48.
    rows.push(if video { 2.0 * 56.0 + 48.0 } else { 2.0 * 48.0 });
    if video && !options.audio_available {
        rows.push(CHOICE_LABEL);
    }
    rows.push(choice);
    if !video {
        rows.push(choice);
    }
    if video || options.format == "jpeg" {
        rows.push(choice);
    }
    rows.push(64.0);
    // The Advanced row is a recording's: the rate, the height and the encoder.
    if video {
        rows.push(48.0);
        if options.advanced {
            rows.push(3.0 * choice + 2.0 * 12.0);
        }
    }
    rows.iter().sum::<f32>() + (rows.len() as f32 - 1.0) * 12.0 + 32.0
}

/// How far the toolbar's pages have come, and where each is on the card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapturePages {
    /// `settingsProgress`, 0 for the compact page and 1 for the settings page: the compact page fades out over its first half
    /// and the settings page in over the second.
    pub progress: f32,
    /// Where the compact page's top left is on the card (the card grows under it, so it stays where it was on the output).
    pub compact_at: (f32, f32),
    /// The same for the settings page.
    pub options_at: (f32, f32),
    /// The settings page's height.
    pub options_height: f32,
    /// The card's size now.
    pub card: (f32, f32),
}

impl CapturePages {
    /// The compact page at rest on a card of 320 by 176 (the card's top left is the page's origin).
    pub fn compact() -> Self {
        Self {
            progress: 0.0,
            compact_at: (0.0, 0.0),
            options_at: (0.0, 0.0),
            options_height: CAPTURE_COMPACT_HEIGHT,
            card: (CAPTURE_COMPACT_WIDTH, CAPTURE_COMPACT_HEIGHT),
        }
    }

    /// The settings page at rest on a card 360 wide and `height` high.
    pub fn settings(height: f32) -> Self {
        Self {
            progress: 1.0,
            compact_at: (0.0, 0.0),
            options_at: (0.0, 0.0),
            options_height: height,
            card: (CAPTURE_EXPANDED_WIDTH, height),
        }
    }
}

/// What the toolbar shows.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureToolbarView {
    /// The target.
    pub target: CaptureTarget,
    /// Whether a screenshot or a recording.
    pub kind: CaptureKind,
    /// Whether the window target can be chosen.
    pub window_enabled: bool,
    /// Whether the mode can be changed (not while a caller's request fixes it).
    pub kind_enabled: bool,
    /// Whether the recorder is up: the shutter's tooltip says it is still being prepared until it is.
    pub ready: bool,
    /// Whether the shutter can be pressed.
    pub shutter_enabled: bool,
    /// Whether the pointer is in the picture.
    pub cursor: bool,
    /// Where the pages are.
    pub pages: CapturePages,
    /// The settings page.
    pub options: CaptureOptionsView,
}

/// A press on the toolbar's background that may move the card: the owner reads the pointer's place in the card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CaptureDrag {
    /// The press went down at this place of the card.
    Start(f32, f32),
    /// The pointer moved, at this place of the card.
    Move(f32, f32),
    /// The press ended.
    End,
}

/// What a press on the toolbar does.
#[derive(Clone, PartialEq)]
pub struct CaptureToolbarActions {
    /// A target button.
    pub on_target: EventHandler<CaptureTarget>,
    /// A button of the mode pill.
    pub on_kind: EventHandler<CaptureKind>,
    /// The shutter.
    pub on_shutter: EventHandler<()>,
    /// The cursor toggle.
    pub on_cursor: EventHandler<()>,
    /// The settings toggle.
    pub on_settings: EventHandler<()>,
    /// The settings page's back button.
    pub on_back: EventHandler<()>,
    /// A preference changed: its key, as `Options::set` takes it, and the new value.
    pub on_option: EventHandler<(String, String)>,
    /// The Advanced row.
    pub on_advanced: EventHandler<()>,
    /// The Save to row: choose a folder.
    pub on_folder: EventHandler<()>,
    /// Reset in the Save to row: use the default folder.
    pub on_folder_reset: EventHandler<()>,
    /// The card's background was pressed and maybe dragged.
    pub on_drag: EventHandler<CaptureDrag>,
    /// The pointer came on a button that has a tooltip (its box and its text) or left it.
    pub on_tip: CaptureTip,
}

impl CaptureToolbarActions {
    /// Actions that do nothing, for a specimen or a test.
    pub fn inert() -> Self {
        Self {
            on_target: EventHandler::new(|_: CaptureTarget| {}),
            on_kind: EventHandler::new(|_: CaptureKind| {}),
            on_shutter: EventHandler::new(|()| {}),
            on_cursor: EventHandler::new(|()| {}),
            on_settings: EventHandler::new(|()| {}),
            on_back: EventHandler::new(|()| {}),
            on_option: EventHandler::new(|_: (String, String)| {}),
            on_advanced: EventHandler::new(|()| {}),
            on_folder: EventHandler::new(|()| {}),
            on_folder_reset: EventHandler::new(|()| {}),
            on_drag: EventHandler::new(|_: CaptureDrag| {}),
            on_tip: EventHandler::new(|_: Option<(AnchorRect, String)>| {}),
        }
    }
}

/// The toolbar's content: the pages, to go on a card of the owner's size.
pub fn capture_toolbar(view: CaptureToolbarView, actions: CaptureToolbarActions) -> CaptureToolbar {
    CaptureToolbar { view, actions }
}

/// See [`capture_toolbar`].
#[derive(PartialEq)]
pub struct CaptureToolbar {
    view: CaptureToolbarView,
    actions: CaptureToolbarActions,
}

/// What a button tells the owner about its tooltip: its box and its text while the pointer is on it, nothing when it leaves.
pub type CaptureTip = EventHandler<Option<(AnchorRect, String)>>;

/// A button's way to ask for its tooltip (`ShellTooltip` on `CaptureButton`, the mode buttons and the shutter).
#[derive(Clone, PartialEq)]
struct TipHook {
    on_tip: CaptureTip,
    text: String,
}

impl TipHook {
    fn show(&self, area: Area) {
        self.on_tip
            .call(Some((AnchorRect::of(&area), self.text.clone())));
    }

    fn hide(&self) {
        self.on_tip.call(None);
    }
}

/// Makes a toolbar button one Tab stop, as the QML's `activeFocusOnTab` buttons are (`ActionButton.qml:23`): the ring shows on
/// keyboard focus, Space and Enter press it. Enter is the tool's own key first (`Core::key`), so only Space reaches a button
/// while a capture can be taken.
fn tab_stop(
    button: Rect,
    a11y_id: AccessibilityId,
    focus: Focus,
    enabled: bool,
    on_activate: EventHandler<()>,
) -> Rect {
    button
        .a11y_id(a11y_id)
        .a11y_focusable(enabled)
        .on_key_down(move |event: Event<KeyboardEventData>| {
            if enabled && is_activation_key(&event.key) {
                event.stop_propagation();
                on_activate.call(());
            }
        })
        .focusable_inside(focus)
}

/// An icon button of the toolbar: a control surface with a symbolic icon (`CaptureButton`), 36 px square with an 18 px icon.
#[derive(PartialEq)]
struct IconButton {
    name: &'static str,
    icon: &'static str,
    label: String,
    icon_size: f32,
    chosen: bool,
    tip: Option<TipHook>,
    on_press: EventHandler<()>,
}

impl Component for IconButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let on_press = self.on_press.clone();
        let tip = self.tip.clone();
        let tip_out = self.tip.clone();
        let mut area = use_state(Area::default);
        let base = if self.chosen {
            Paint::Desk(DeskPaint::Hover)
        } else {
            Paint::Transparent
        };
        let state = ControlState {
            hovered: hovering(),
            pressed: pressing(),
            selected: false,
            enabled: true,
            focused: false,
        };
        let activate = self.on_press.clone();
        let button = control_surface(&tokens, base, state, Radius::Inner)
            .component(self.name)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone())
            .width(Size::px(BUTTON))
            .height(Size::px(BUTTON))
            .tw(
                &tokens,
                &[flex_row(), items(Align::Center), justify(Align::Center)],
            )
            .on_sized(move |event: Event<SizedEventData>| area.set_if_modified(event.area))
            .on_pointer_enter(move |_| {
                hovering.set(true);
                if let Some(tip) = &tip {
                    tip.show(area());
                }
            })
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
                if let Some(tip) = &tip_out {
                    tip.hide();
                }
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                pressing.set(true);
                press.begin(&event, None);
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
            .on_global_pointer_up(move |_| {
                press.release();
                pressing.set_if_modified(false);
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if press.tap(&event) {
                    on_press.call(());
                }
            })
            .child(
                symbolic_icon(self.icon)
                    .edge(self.icon_size)
                    .colour(DeskPaint::Text.color(&tokens)),
            );
        tab_stop(button, a11y_id, focus(), true, activate)
    }
}

/// One of the three target buttons: an icon over its name on a 12 px control surface, 80 px high.
#[derive(PartialEq)]
struct TargetButton {
    target: CaptureTarget,
    selected: bool,
    enabled: bool,
    on_press: EventHandler<CaptureTarget>,
}

impl Component for TargetButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let target = self.target;
        let on_press = self.on_press.clone();
        let (name, icon, text_id) = match target {
            CaptureTarget::Region => (
                "CaptureTargetRegion",
                "capture-selection-symbolic",
                i18n_id!("ui-capture-target-region"),
            ),
            CaptureTarget::Screen => (
                "CaptureTargetScreen",
                "capture-screen-symbolic",
                i18n_id!("ui-capture-target-screen"),
            ),
            CaptureTarget::Window => (
                "CaptureTargetWindow",
                "capture-window-symbolic",
                i18n_id!("ui-capture-target-window"),
            ),
        };
        let state = ControlState {
            hovered: hovering(),
            pressed: pressing(),
            selected: false,
            enabled: self.enabled,
            focused: false,
        };
        let base = if self.selected {
            Paint::Desk(DeskPaint::Hover)
        } else {
            Paint::Transparent
        };
        let ink = if self.enabled {
            DeskPaint::Text
        } else {
            DeskPaint::Muted
        };
        let enabled = self.enabled;
        let text = crate::i18n::text(text_id);
        let activate = EventHandler::new({
            let on_press = self.on_press.clone();
            move |()| on_press.call(target)
        });
        let button = control_surface(&tokens, base, state, Radius::Control)
            .component(name)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(text.clone())
            .a11y_enabled(enabled)
            .tw(
                &tokens,
                &[
                    flex_col(),
                    items(Align::Center),
                    justify(Align::Center),
                    gap(S2),
                ],
            )
            .on_pointer_enter(move |_| hovering.set(true))
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                if enabled {
                    pressing.set(true);
                    press.begin(&event, None);
                }
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
            .on_global_pointer_up(move |_| {
                press.release();
                pressing.set_if_modified(false);
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if enabled && press.tap(&event) {
                    on_press.call(target);
                }
            })
            .child(
                symbolic_icon(icon)
                    .size(IconSize::Large)
                    .colour(ink.color(&tokens)),
            )
            .child(
                DESK_SMALL
                    .label_filled(&tokens, text, ink.color(&tokens))
                    .max_lines(1),
            );
        tab_stop(button, a11y_id, focus(), enabled, activate).expanded()
    }
}

/// The mode pill: two 35 by 26 buttons on a 76 by 32 rail (`CaptureTool.qml:1225-1270`).
#[derive(PartialEq)]
struct ModePill {
    kind: CaptureKind,
    enabled: bool,
    on_tip: CaptureTip,
    on_kind: EventHandler<CaptureKind>,
}

/// One button of the pill.
#[derive(PartialEq)]
struct ModeButton {
    kind: CaptureKind,
    checked: bool,
    enabled: bool,
    on_tip: CaptureTip,
    on_press: EventHandler<CaptureKind>,
}

impl Component for ModeButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let mut hovering = use_state(|| false);
        let press = use_press();
        let kind = self.kind;
        let enabled = self.enabled;
        let on_press = self.on_press.clone();
        let tip = TipHook {
            on_tip: self.on_tip.clone(),
            text: crate::i18n::text(match kind {
                CaptureKind::Screenshot => i18n_id!("ui-capture-kind-screenshot"),
                CaptureKind::Recording => i18n_id!("ui-capture-kind-recording"),
            }),
        };
        let tip_out = tip.clone();
        let mut area = use_state(Area::default);
        let (name, icon, text_id) = match kind {
            CaptureKind::Screenshot => (
                "CaptureModeScreenshot",
                "camera-photo-symbolic",
                i18n_id!("ui-capture-kind-screenshot"),
            ),
            CaptureKind::Recording => (
                "CaptureModeRecording",
                "video-generic-symbolic",
                i18n_id!("ui-capture-kind-recording"),
            ),
        };
        let fill_colour = if self.checked {
            DeskPaint::Text.color(&tokens)
        } else if hovering() && enabled {
            DeskPaint::Hover.color(&tokens)
        } else {
            Paint::Transparent.color(&tokens)
        };
        // The icon is the dark of the lock screen on the light chosen button, the text colour otherwise.
        let ink = if self.checked {
            DeskPaint::Background.color(&tokens)
        } else {
            DeskPaint::Text.color(&tokens)
        };
        let activate = EventHandler::new({
            let on_press = self.on_press.clone();
            move |()| on_press.call(kind)
        });
        let button = rect()
            .component(name)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(crate::i18n::text(text_id))
            .a11y_enabled(enabled)
            .width(Size::px(MODE_WIDTH))
            .height(Size::px(MODE_HEIGHT))
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    justify(Align::Center),
                    rounded(Radius::Pill),
                    fill(fill_colour),
                ],
            )
            .on_sized(move |event: Event<SizedEventData>| area.set_if_modified(event.area))
            .on_pointer_enter(move |_| {
                hovering.set(true);
                tip.show(area());
            })
            .on_pointer_leave(move |_| {
                hovering.set(false);
                tip_out.hide();
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                if enabled {
                    press.begin(&event, None);
                }
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
            .on_global_pointer_up(move |_| press.release())
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if enabled && press.tap(&event) {
                    on_press.call(kind);
                }
            })
            .child(symbolic_icon(icon).size(IconSize::Control).colour(ink));
        tab_stop(button, a11y_id, focus(), enabled, activate)
    }
}

impl Component for ModePill {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let on = |kind: CaptureKind| {
            ModeButton {
                kind,
                checked: self.kind == kind,
                enabled: self.enabled,
                on_tip: self.on_tip.clone(),
                on_press: self.on_kind.clone(),
            }
            .into_element()
        };
        rect()
            .component("CaptureMode")
            .width(Size::px(PILL_WIDTH))
            .height(Size::px(PILL_HEIGHT))
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    p(Space::new(3.0, 3.0)),
                    rounded(Radius::Pill),
                    bg(paint(DeskPaint::Elevated)),
                ],
            )
            .child(on(CaptureKind::Screenshot))
            .child(on(CaptureKind::Recording))
    }
}

/// The shutter: a 48 px ring round a disc that is the text colour for a picture and the recording red for a video.
#[derive(PartialEq)]
struct Shutter {
    kind: CaptureKind,
    enabled: bool,
    label: String,
    tip: TipHook,
    on_press: EventHandler<()>,
}

impl Component for Shutter {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let enabled = self.enabled;
        let on_press = self.on_press.clone();
        let tip = self.tip.clone();
        let tip_out = self.tip.clone();
        let mut area = use_state(Area::default);
        let disc = match self.kind {
            CaptureKind::Screenshot => DeskPaint::Text,
            CaptureKind::Recording => DeskPaint::RecordingIndicator,
        };
        let opacity = if pressing() && enabled {
            0.65
        } else if hovering() && enabled {
            0.85
        } else {
            1.0
        };
        let activate = self.on_press.clone();
        let button = rect()
            .component("CaptureShutter")
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.label.clone())
            .a11y_enabled(enabled)
            .width(Size::px(SHUTTER))
            .height(Size::px(SHUTTER))
            .opacity(if enabled { 1.0 } else { 0.4 })
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    justify(Align::Center),
                    rounded(Radius::Pill),
                    border(Line::Ring(paint(DeskPaint::Text))),
                ],
            )
            .on_sized(move |event: Event<SizedEventData>| area.set_if_modified(event.area))
            .on_pointer_enter(move |_| {
                hovering.set(true);
                tip.show(area());
            })
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
                tip_out.hide();
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                if enabled {
                    pressing.set(true);
                    press.begin(&event, None);
                }
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
            .on_global_pointer_up(move |_| {
                press.release();
                pressing.set_if_modified(false);
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if enabled && press.tap(&event) {
                    on_press.call(());
                }
            })
            .child(
                rect()
                    .width(Size::px(SHUTTER_DISC))
                    .height(Size::px(SHUTTER_DISC))
                    .opacity(opacity)
                    .tw(&tokens, &[rounded(Radius::Pill), bg(paint(disc))]),
            );
        tab_stop(button, a11y_id, focus(), enabled, activate)
    }
}

/// A row of the settings page (`CaptureOptionRow`): a title with an optional subtitle, and at the right a switch or a chevron.
#[derive(PartialEq)]
struct OptionRow {
    name: &'static str,
    title: String,
    subtitle: Option<String>,
    height: f32,
    toggle: Option<(bool, bool)>,
    on_toggle: Option<EventHandler<bool>>,
    /// A navigation row: a chevron, rotated by `chevron`, and a press.
    navigation: Option<f32>,
    action: Option<(String, EventHandler<()>)>,
    on_press: Option<EventHandler<()>>,
}

impl Component for OptionRow {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let interactive = self.on_press.is_some();
        let state = ControlState {
            hovered: hovering() && interactive,
            pressed: pressing() && interactive,
            selected: false,
            enabled: true,
            focused: false,
        };
        let on_press = self.on_press.clone();
        let titles = rect()
            .tw(
                &tokens,
                &[w_flex(), flex_col(), gap(Space::new(1.0, 1.0)), pl(S3)],
            )
            .child(DESK_TEXT.label(&tokens, self.title.clone()).max_lines(1))
            .maybe_child(self.subtitle.clone().map(|subtitle| {
                DESK_CAPTION
                    .label(&tokens, subtitle)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
            }));
        let trailing: Option<Element> = match (self.toggle, &self.on_toggle) {
            (Some((on, enabled)), Some(on_toggle)) => Some(
                rect()
                    .opacity(if enabled { 1.0 } else { 0.45 })
                    .child(control_switch(on, {
                        let on_toggle = on_toggle.clone();
                        move |next: bool| {
                            if enabled {
                                on_toggle.call(next);
                            }
                        }
                    }))
                    .into_element(),
            ),
            _ => None,
        };
        let action = self.action.clone().map(|(label, on_action)| {
            crate::desktop::desk_button(label, on_action)
                .compact()
                .flat()
                .into_element()
        });
        // The chevron turns over `Theme.motion` along out cubic (`ControlRow.qml:186-191`), as a navigation row's does.
        let turn = use_tween_curve(
            self.navigation.unwrap_or(0.0),
            DeskMotion::Quick.duration(&tokens),
            DeskMotion::Quick.curve(),
        );
        let chevron = self.navigation.map(|_| {
            rect()
                .rotate(turn)
                .child(
                    symbolic_icon("go-next-symbolic")
                        .size(IconSize::Mark)
                        .colour(DeskPaint::Muted.color(&tokens)),
                )
                .into_element()
        });
        let row = control_surface(&tokens, Paint::Transparent, state, Radius::Inner)
            .component(self.name)
            .height(Size::px(self.height))
            .width(Size::fill())
            .tw(&tokens, &[flex_row(), items(Align::Center), pr(S3)])
            .child(titles)
            .maybe_child(action)
            .maybe_child(trailing)
            .maybe_child(chevron);
        if interactive {
            let activate = EventHandler::new({
                let on_press = on_press.clone();
                move |()| {
                    if let Some(on_press) = &on_press {
                        on_press.call(());
                    }
                }
            });
            let row = row
                .a11y_role(AccessibilityRole::Button)
                .a11y_alt(self.title.clone())
                .on_pointer_enter(move |_| hovering.set(true))
                .on_pointer_leave(move |_| {
                    hovering.set(false);
                    pressing.set_if_modified(false);
                })
                .on_pointer_down(move |event: Event<PointerEventData>| {
                    event.stop_propagation();
                    pressing.set(true);
                    press.begin(&event, None);
                })
                .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
                .on_global_pointer_up(move |_| {
                    press.release();
                    pressing.set_if_modified(false);
                })
                .on_press(move |event: Event<PressEventData>| {
                    event.stop_propagation();
                    if press.tap(&event) {
                        if let Some(on_press) = &on_press {
                            on_press.call(());
                        }
                    }
                });
            tab_stop(row, a11y_id, focus(), true, activate)
                .width(Size::fill())
                .height(Size::px(self.height))
                .into_element()
        } else {
            row.into_element()
        }
    }
}

/// A labelled choice of the settings page: a muted 12 px label over a segmented rail 36 px high (`Choice`).
fn choice(
    tokens: &crate::theme::Tokens,
    label_id: &'static str,
    key: &'static str,
    options: &[(&'static str, &'static str)],
    value: &str,
    on_option: &EventHandler<(String, String)>,
) -> Element {
    let rows: Vec<(String, String)> = options
        .iter()
        .map(|(id, text_id)| ((*id).to_owned(), crate::i18n::text(text_id)))
        .collect();
    let on_option = on_option.clone();
    rect()
        .tw(tokens, &[flex_col(), gap(S2), w_full()])
        .child(
            rect().tw(tokens, &[pl(S3)]).child(
                DESK_CAPTION
                    .label(tokens, crate::i18n::text(label_id))
                    .max_lines(1),
            ),
        )
        .child(
            segment_rail(rows, value, move |next: String| {
                on_option.call((key.to_owned(), next));
            })
            .fill()
            .sized(OPTIONS_WIDTH, BUTTON),
        )
        .into_element()
}

/// The settings page (`CaptureOptions.qml`).
#[derive(PartialEq)]
struct OptionsPage {
    options: CaptureOptionsView,
    actions: CaptureToolbarActions,
}

impl Component for OptionsPage {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let options = &self.options;
        let actions = &self.actions;
        let video = options.video;
        let system = matches!(options.audio.as_str(), "system" | "both");
        let microphone = matches!(options.audio.as_str(), "microphone" | "both");
        let set_audio = {
            let on_option = actions.on_option.clone();
            move |system: bool, microphone: bool| {
                let value = match (system, microphone) {
                    (true, true) => "both",
                    (true, false) => "system",
                    (false, true) => "microphone",
                    (false, false) => "none",
                };
                on_option.call(("audio".to_owned(), value.to_owned()));
            }
        };
        let toggle_row = |name: &'static str,
                          title: String,
                          subtitle: Option<String>,
                          height: f32,
                          on: bool,
                          enabled: bool,
                          handler: EventHandler<bool>| {
            OptionRow {
                name,
                title,
                subtitle,
                height,
                toggle: Some((on, enabled)),
                on_toggle: Some(handler),
                navigation: None,
                action: None,
                on_press: None,
            }
            .into_element()
        };
        let back = rect()
            .tw(
                &tokens,
                &[flex_row(), items(Align::Center), gap(S2), w_full()],
            )
            .child(IconButton {
                name: "CaptureSettingsBack",
                icon: "go-previous-symbolic",
                label: crate::tr!("ui-capture-back"),
                icon_size: 20.0,
                chosen: false,
                tip: None,
                on_press: actions.on_back.clone(),
            })
            .child(
                DESK_TEXT_STRONG
                    .label(
                        &tokens,
                        if video {
                            crate::tr!("ui-capture-settings-recording")
                        } else {
                            crate::tr!("ui-capture-settings-screenshot")
                        },
                    )
                    .max_lines(1),
            );

        let toggles = rect()
            .tw(&tokens, &[flex_col(), w_full()])
            .maybe_child(video.then(|| {
                toggle_row(
                    "CaptureSystemAudio",
                    crate::tr!("ui-capture-system-audio"),
                    Some(crate::tr!("ui-capture-system-audio-hint")),
                    56.0,
                    system,
                    options.audio_available,
                    {
                        let set_audio = set_audio.clone();
                        EventHandler::new(move |on: bool| set_audio(on, microphone))
                    },
                )
            }))
            .maybe_child(video.then(|| {
                toggle_row(
                    "CaptureMicrophone",
                    crate::tr!("ui-capture-microphone"),
                    Some(crate::tr!("ui-capture-microphone-hint")),
                    56.0,
                    microphone,
                    options.audio_available,
                    {
                        let set_audio = set_audio.clone();
                        EventHandler::new(move |on: bool| set_audio(system, on))
                    },
                )
            }))
            .child(toggle_row(
                "CapturePointer",
                crate::tr!("ui-capture-pointer"),
                None,
                48.0,
                options.cursor,
                true,
                {
                    let on_option = actions.on_option.clone();
                    EventHandler::new(move |on: bool| {
                        on_option.call(("cursor".to_owned(), on.to_string()))
                    })
                },
            ))
            .maybe_child((!video).then(|| {
                toggle_row(
                    "CaptureCopy",
                    crate::tr!("ui-capture-copy"),
                    None,
                    48.0,
                    options.copy,
                    true,
                    {
                        let on_option = actions.on_option.clone();
                        EventHandler::new(move |on: bool| {
                            on_option.call(("copy".to_owned(), on.to_string()))
                        })
                    },
                )
            }));

        let note = (video && !options.audio_available).then(|| {
            DESK_CAPTION
                .paragraph_filled(
                    &tokens,
                    crate::tr!("ui-capture-audio-unavailable"),
                    DeskPaint::Muted.color(&tokens),
                )
                .into_element()
        });

        let folder = {
            let subtitle = if options.directory.is_empty() {
                if video {
                    crate::tr!("ui-capture-folder-videos")
                } else {
                    crate::tr!("ui-capture-folder-pictures")
                }
            } else {
                options.directory.clone()
            };
            OptionRow {
                name: "CaptureSaveFolder",
                title: crate::tr!("ui-capture-folder"),
                subtitle: Some(subtitle),
                height: 64.0,
                toggle: None,
                on_toggle: None,
                navigation: Some(0.0),
                action: (!options.directory.is_empty()).then(|| {
                    (
                        crate::tr!("ui-capture-folder-reset"),
                        actions.on_folder_reset.clone(),
                    )
                }),
                on_press: Some(actions.on_folder.clone()),
            }
        };
        let advanced_row = OptionRow {
            name: "CaptureAdvanced",
            title: crate::tr!("ui-capture-advanced"),
            subtitle: None,
            height: 48.0,
            toggle: None,
            on_toggle: None,
            navigation: Some(if options.advanced { 90.0 } else { 0.0 }),
            action: None,
            on_press: Some(actions.on_advanced.clone()),
        };
        // The Advanced row holds a recording's choices (rate, height, encoder); a screenshot has none.
        let advanced = (options.advanced && video).then(|| {
            rect()
                .tw(&tokens, &[flex_col(), gap(S3), w_full()])
                .maybe_child(video.then(|| {
                    choice(
                        &tokens,
                        i18n_id!("ui-capture-fps"),
                        "fps",
                        &[
                            ("15", i18n_id!("ui-capture-fps-15")),
                            ("30", i18n_id!("ui-capture-fps-30")),
                            ("60", i18n_id!("ui-capture-fps-60")),
                        ],
                        &options.fps,
                        &actions.on_option,
                    )
                }))
                .maybe_child(video.then(|| {
                    choice(
                        &tokens,
                        i18n_id!("ui-capture-height"),
                        "maxHeight",
                        &[
                            ("720", i18n_id!("ui-capture-height-720")),
                            ("1080", i18n_id!("ui-capture-height-1080")),
                            ("1440", i18n_id!("ui-capture-height-1440")),
                            ("2160", i18n_id!("ui-capture-height-2160")),
                            ("0", i18n_id!("ui-capture-height-native")),
                        ],
                        &options.max_height,
                        &actions.on_option,
                    )
                }))
                .maybe_child(video.then(|| {
                    choice(
                        &tokens,
                        i18n_id!("ui-capture-encoder"),
                        "encoder",
                        &[
                            ("auto", i18n_id!("ui-capture-automatic")),
                            ("cpu", i18n_id!("ui-capture-software")),
                        ],
                        &options.encoder,
                        &actions.on_option,
                    )
                }))
        });

        let column = rect()
            .tw(&tokens, &[flex_col(), gap(S3), w_full()])
            .child(back)
            .child(toggles)
            .maybe_child(note)
            .child(choice(
                &tokens,
                i18n_id!("ui-capture-delay"),
                "delay",
                &[
                    ("0", i18n_id!("ui-capture-delay-off")),
                    ("3", i18n_id!("ui-capture-delay-3")),
                    ("5", i18n_id!("ui-capture-delay-5")),
                    ("10", i18n_id!("ui-capture-delay-10")),
                ],
                &options.delay,
                &actions.on_option,
            ))
            .maybe_child((!video).then(|| {
                choice(
                    &tokens,
                    i18n_id!("ui-capture-format"),
                    "format",
                    &[
                        ("png", i18n_id!("ui-capture-format-png")),
                        ("jpeg", i18n_id!("ui-capture-format-jpeg")),
                    ],
                    &options.format,
                    &actions.on_option,
                )
            }))
            .maybe_child((video || options.format == "jpeg").then(|| {
                choice(
                    &tokens,
                    i18n_id!("ui-capture-quality"),
                    "quality",
                    &[
                        ("compact", i18n_id!("ui-capture-quality-compact")),
                        ("balanced", i18n_id!("ui-capture-quality-balanced")),
                        ("high", i18n_id!("ui-capture-quality-high")),
                    ],
                    &options.quality,
                    &actions.on_option,
                )
            }))
            .child(folder)
            .maybe_child(video.then_some(advanced_row))
            .maybe_child(advanced);
        // 16 px in, with the 14 px that the scroll bar's gutter keeps (`width: parent.width - 14`).
        ScrollView::new()
            .width(Size::fill())
            .height(Size::fill())
            .show_scrollbar(true)
            .child(
                rect()
                    .tw(&tokens, &[p(space::POPUP_PAD)])
                    .child(rect().width(Size::px(OPTIONS_WIDTH)).child(column)),
            )
    }
}

impl Component for CaptureToolbar {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let view = &self.view;
        let actions = &self.actions;
        let pages = view.pages;
        let progress = pages.progress.clamp(0.0, 1.0);
        let on_drag = actions.on_drag.clone();
        let mut dragging = use_state(|| false);
        let drag_start = on_drag.clone();
        let drag_move = on_drag.clone();
        let drag_end = on_drag;

        let compact_opacity = (1.0 - progress * 2.0).max(0.0);
        let options_opacity = (progress * 2.0 - 1.0).max(0.0);

        let targets = rect()
            .height(Size::px(TARGET_HEIGHT))
            .tw(&tokens, &[flex_row(), gap(S2), w_full(), grow_children()])
            .children(
                [
                    CaptureTarget::Region,
                    CaptureTarget::Screen,
                    CaptureTarget::Window,
                ]
                .map(|target| {
                    rect()
                        .key(target as usize)
                        .tw(&tokens, &[w_flex()])
                        .child(TargetButton {
                            target,
                            selected: view.target == target,
                            enabled: target != CaptureTarget::Window || view.window_enabled,
                            on_press: actions.on_target.clone(),
                        })
                        .into_element()
                }),
            );
        let controls = rect()
            .width(Size::fill())
            .height(Size::px(CONTROLS_HEIGHT))
            .child(
                rect()
                    .position(Position::new_absolute().top(8.0).left(0.0))
                    .child(ModePill {
                        kind: view.kind,
                        enabled: view.kind_enabled,
                        on_tip: actions.on_tip.clone(),
                        on_kind: actions.on_kind.clone(),
                    }),
            )
            .child(
                rect()
                    .position(Position::new_absolute().top(0.0).left((288.0 - 48.0) / 2.0))
                    .child(Shutter {
                        kind: view.kind,
                        enabled: view.shutter_enabled,
                        label: match view.kind {
                            CaptureKind::Screenshot => crate::tr!("ui-capture-shutter-screenshot"),
                            CaptureKind::Recording => crate::tr!("ui-capture-shutter-recording"),
                        },
                        tip: TipHook {
                            on_tip: actions.on_tip.clone(),
                            text: if view.ready {
                                crate::tr!(
                                    "ui-capture-shutter-hint",
                                    name = match view.kind {
                                        CaptureKind::Screenshot =>
                                            crate::tr!("ui-capture-shutter-screenshot"),
                                        CaptureKind::Recording =>
                                            crate::tr!("ui-capture-shutter-recording"),
                                    }
                                )
                            } else {
                                crate::tr!("ui-capture-preparing")
                            },
                        },
                        on_press: actions.on_shutter.clone(),
                    }),
            )
            .child(
                rect()
                    .position(Position::new_absolute().top(6.0).left(288.0 - 76.0))
                    .tw(&tokens, &[flex_row(), gap(Space::new(4.0, 4.0))])
                    .child(IconButton {
                        name: "CaptureCursorToggle",
                        icon: "capture-cursor-symbolic",
                        label: if view.cursor {
                            crate::tr!("ui-capture-cursor-on")
                        } else {
                            crate::tr!("ui-capture-cursor-off")
                        },
                        icon_size: 18.0,
                        chosen: view.cursor,
                        tip: Some(TipHook {
                            on_tip: actions.on_tip.clone(),
                            text: if view.cursor {
                                crate::tr!("ui-capture-cursor-on")
                            } else {
                                crate::tr!("ui-capture-cursor-off")
                            },
                        }),
                        on_press: actions.on_cursor.clone(),
                    })
                    .child(IconButton {
                        name: "CaptureSettingsToggle",
                        icon: "preferences-other-symbolic",
                        label: crate::tr!("ui-capture-settings"),
                        icon_size: 18.0,
                        chosen: progress > 0.5,
                        tip: Some(TipHook {
                            on_tip: actions.on_tip.clone(),
                            text: crate::tr!("ui-capture-settings"),
                        }),
                        on_press: actions.on_settings.clone(),
                    }),
            );
        let compact = (compact_opacity > 0.0).then(|| {
            at(CaptureRect::new(
                pages.compact_at.0 + PAGE_INSET - EDGE - progress * PAGE_SLIDE,
                pages.compact_at.1 + PAGE_INSET - EDGE,
                COMPACT_PAGE_WIDTH,
                COMPACT_PAGE_HEIGHT,
            ))
            .component("CaptureCompact")
            .opacity(compact_opacity)
            .tw(&tokens, &[flex_col(), gap(S4)])
            .child(targets)
            .child(controls)
        });
        let settings = (options_opacity > 0.0).then(|| {
            at(CaptureRect::new(
                pages.options_at.0 - EDGE + (1.0 - progress) * PAGE_SLIDE,
                pages.options_at.1 - EDGE,
                CAPTURE_EXPANDED_WIDTH,
                pages.options_height,
            ))
            .component("CaptureSettingsPage")
            .opacity(options_opacity)
            .child(OptionsPage {
                options: view.options.clone(),
                actions: actions.clone(),
            })
        });
        // The card's background drags the card; a button stops the press before it gets here.
        let pages_box = rect()
            .component("CaptureToolbar")
            .expanded()
            .on_pointer_down(move |event: Event<PointerEventData>| {
                dragging.set(true);
                let at = event.element_location();
                drag_start.call(CaptureDrag::Start(at.x as f32 + EDGE, at.y as f32 + EDGE));
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| {
                if *dragging.peek() {
                    let at = event.element_location();
                    drag_move.call(CaptureDrag::Move(at.x as f32 + EDGE, at.y as f32 + EDGE));
                }
            })
            .on_global_pointer_up(move |_| {
                if *dragging.peek() {
                    dragging.set(false);
                    drag_end.call(CaptureDrag::End);
                }
            })
            .maybe_child(compact)
            .maybe_child(settings);
        // The card: `Theme.surface`, the host drawing its corners, outlines and blur, and nothing round the pages.
        popup_card(pages_box.into_element())
            .draw(ChromeDraw::Host)
            .surface(DeskPaint::Panel)
            .inset(space::EDGE)
            .width_px(pages.card.0)
            .height_px(pages.card.1)
    }
}

/// The close button that overhangs the toolbar's top right corner: 32 px, round, on its own card.
pub fn capture_close_button(
    on_press: impl Into<EventHandler<()>>,
    on_tip: impl Into<CaptureTip>,
) -> CaptureCloseButton {
    CaptureCloseButton {
        on_press: on_press.into(),
        on_tip: on_tip.into(),
    }
}

/// See [`capture_close_button`].
#[derive(PartialEq)]
pub struct CaptureCloseButton {
    on_press: EventHandler<()>,
    on_tip: CaptureTip,
}

impl Component for CaptureCloseButton {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let a11y_id = use_a11y();
        let focus = use_focus(a11y_id);
        let mut hovering = use_state(|| false);
        let mut pressing = use_state(|| false);
        let press = use_press();
        let on_press = self.on_press.clone();
        let tip = TipHook {
            on_tip: self.on_tip.clone(),
            text: crate::tr!("ui-capture-cancel-hint"),
        };
        let tip_out = tip.clone();
        let colour = if pressing() {
            DeskPaint::CaptureClosePressed
        } else if hovering() {
            DeskPaint::CaptureCloseHover
        } else {
            DeskPaint::CaptureClose
        };
        let activate = self.on_press.clone();
        // The card holds one stop and its tree keeps the focus on it from the start: the Tab that hands the keyboard over to the card
        // lands on the button, and the next Tab goes past it and hands the keyboard back (`Core::focus_toolbar`).
        let button = rect()
            .a11y_auto_focus(true)
            .component("CaptureClose")
            .expanded()
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(crate::tr!("ui-capture-cancel"))
            .tw(
                &tokens,
                &[
                    flex_row(),
                    items(Align::Center),
                    justify(Align::Center),
                    fill(colour.color(&tokens)),
                ],
            )
            .on_pointer_enter(move |_| {
                hovering.set(true);
                tip.show(Area::new(
                    (0.0, 0.0).into(),
                    (CLOSE_SIDE, CLOSE_SIDE).into(),
                ));
            })
            .on_pointer_leave(move |_| {
                hovering.set(false);
                pressing.set_if_modified(false);
                tip_out.hide();
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                pressing.set(true);
                press.begin(&event, None);
            })
            .on_global_pointer_move(move |event: Event<PointerEventData>| press.moved(&event))
            .on_global_pointer_up(move |_| {
                press.release();
                pressing.set_if_modified(false);
            })
            .on_press(move |event: Event<PressEventData>| {
                event.stop_propagation();
                if press.tap(&event) {
                    on_press.call(());
                }
            })
            .child(
                symbolic_icon("window-close-symbolic")
                    .edge(18.0)
                    .colour(DeskPaint::Text.color(&tokens)),
            );
        tab_stop(button, a11y_id, focus(), true, activate).expanded()
    }
}
