//! The metric graph: `MetricGraph.qml`, the sparkline of the bar's readouts and the history charts of the metrics popup.
//!
//! It plots series of `(time, value)` against a window of time that ends at `end` and lasts `duration` (the bar's
//! sparkline is the last 60 s). A gap in the data is a gap in the line: a missing value, or more than 5 s between two
//! points, ends a segment, so nothing is ever drawn as zero. The first series has a fill that fades from 22 % to 2 % of its
//! colour under the line; each series ends in a dot at its newest point.
//!
//! A *detailed* graph (the popup's) is taller: 3 px of room above and below, three grid lines at 0, half and the
//! maximum, a 1.8 px line and a 3 px dot, and it follows the pointer. The pointer inspects the nearest point within
//! 2.5 s: a muted rule at its time, a dot on each series, and [`MetricGraph::on_inspect`] says which time, so the numbers
//! beside the graph can show that reading. With fewer than two points a detailed graph says "Collecting history…".

use std::fmt::Write as _;
use std::rc::Rc;

use bytes::Bytes;
use freya::prelude::*;

use crate::component::ComponentName;
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::TextStyle;

/// A number for SVG: two decimals, no trailing zeros, never `NaN`.
fn svg_num(value: f32) -> String {
    if !value.is_finite() {
        return "0".into();
    }
    let rounded = (value * 100.0).round() / 100.0;
    if rounded == 0.0 {
        "0".into()
    } else {
        format!("{rounded}")
    }
}

/// A vertical gradient over the whole picture (`0..height` in user space, as the QML's canvas gradient runs), from `(offset,
/// colour, opacity)` stops.
fn linear_gradient_user_space(id: &str, height: f32, stops: &[(f32, &str, f32)]) -> String {
    let mut out = format!(
        r#"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="{}">"#,
        svg_num(height)
    );
    for (offset, colour, opacity) in stops {
        let _ = write!(
            out,
            r#"<stop offset="{}" stop-color="{colour}" stop-opacity="{}"/>"#,
            svg_num(*offset),
            svg_num(*opacity)
        );
    }
    out.push_str("</linearGradient>");
    out
}

/// The longest the line is allowed to be broken by a gap before it is: `History.segments` starts a new segment when two
/// points are more than this many milliseconds apart.
pub const GAP_MS: f64 = 5000.0;
/// How near the pointer has to be to a point, in milliseconds, for the graph to inspect it (`History.nearest`).
pub const INSPECT_MS: f64 = 2500.0;

/// One line of a graph.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphSeries {
    /// `(time in ms, value)`, oldest first. A `None` is a reading that was not taken.
    pub points: Rc<Vec<(f64, Option<f64>)>>,
    /// The line's ink.
    pub ink: Paint,
    /// Whether the area under it is filled. The QML fills the first series only.
    pub fill: bool,
}

impl GraphSeries {
    /// A series in the text colour with no fill.
    pub fn new(points: Rc<Vec<(f64, Option<f64>)>>) -> Self {
        Self {
            points,
            ink: Paint::Desk(DeskPaint::Text),
            fill: false,
        }
    }

    pub fn ink(mut self, ink: Paint) -> Self {
        self.ink = ink;
        self
    }

    pub fn filled(mut self) -> Self {
        self.fill = true;
        self
    }
}

/// A value that can be plotted: finite and not negative (`History.valid`).
fn valid(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && *v >= 0.0)
}

/// The runs of consecutive valid points of `points`, none of them more than [`GAP_MS`] from the last (`History.segments`).
pub fn graph_segments(points: &[(f64, Option<f64>)]) -> Vec<Vec<(f64, f64)>> {
    let mut result = Vec::new();
    let mut segment: Vec<(f64, f64)> = Vec::new();
    for &(at, value) in points {
        let value = valid(value);
        let gap = segment.last().is_some_and(|last| at - last.0 > GAP_MS);
        if (value.is_none() || gap) && !segment.is_empty() {
            result.push(std::mem::take(&mut segment));
        }
        if let Some(value) = value {
            segment.push((at, value));
        }
    }
    if !segment.is_empty() {
        result.push(segment);
    }
    result
}

/// The points inside the window that ends at `end` and lasts `duration` (`History.windowPoints`).
pub fn graph_window(
    points: &[(f64, Option<f64>)],
    end: f64,
    duration: f64,
) -> Vec<(f64, Option<f64>)> {
    points
        .iter()
        .copied()
        .filter(|(at, _)| *at >= end - duration && *at <= end)
        .collect()
}

/// The time of the point nearest to `at` when it is within [`INSPECT_MS`] (`History.nearest`).
pub fn graph_nearest(points: &[(f64, Option<f64>)], at: f64) -> Option<f64> {
    let found = points
        .iter()
        .map(|(time, _)| *time)
        .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()))?;
    ((found - at).abs() <= INSPECT_MS).then_some(found)
}

/// The most a series reaches in the window, over valid points (`History.peak`).
pub fn graph_peak(points: &[(f64, Option<f64>)]) -> f64 {
    points
        .iter()
        .filter_map(|(_, value)| valid(*value))
        .fold(0.0, f64::max)
}

/// The scale of a graph with no fixed maximum: the next power of two above the peak of its series, at least 1024
/// (`History.rateMaximum`).
pub fn rate_maximum(series: &[&[(f64, Option<f64>)]]) -> f64 {
    let top = series
        .iter()
        .map(|points| graph_peak(points))
        .fold(1024.0, f64::max);
    2f64.powf(top.log2().ceil())
}

/// A graph of `series`.
pub fn metric_graph(series: impl IntoIterator<Item = GraphSeries>) -> MetricGraph {
    MetricGraph {
        series: series.into_iter().collect(),
        end: 0.0,
        duration: 60_000.0,
        maximum: 100.0,
        height: 12.0,
        width: None,
        detailed: false,
        on_inspect: None,
    }
}

/// See [`metric_graph`].
#[derive(Clone, PartialEq)]
pub struct MetricGraph {
    series: Vec<GraphSeries>,
    end: f64,
    duration: f64,
    maximum: f64,
    height: f32,
    width: Option<f32>,
    detailed: bool,
    on_inspect: Option<EventHandler<Option<f64>>>,
}

impl MetricGraph {
    /// Where the window ends, in milliseconds on the series' clock (`endTime`).
    pub fn end(mut self, end: f64) -> Self {
        self.end = end;
        self
    }

    /// How long the window is, in milliseconds (`duration`).
    pub fn duration(mut self, duration: f64) -> Self {
        self.duration = duration.max(1.0);
        self
    }

    /// The value at the top of the graph (`fixedMaximum`). Use [`rate_maximum`] for a rate.
    pub fn maximum(mut self, maximum: f64) -> Self {
        self.maximum = maximum.max(f64::MIN_POSITIVE);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// A fixed width; by default the graph takes the width it is given.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The popup's graph: grid, thicker line, the pointer's inspection and the empty message.
    pub fn detailed(mut self, detailed: bool) -> Self {
        self.detailed = detailed;
        self
    }

    /// Told the time the pointer inspects (`inspectedPoint`), or `None` when it leaves or is far from every point.
    pub fn on_inspect(mut self, on_inspect: impl Into<EventHandler<Option<f64>>>) -> Self {
        self.on_inspect = Some(on_inspect.into());
        self
    }
}

/// The scene: the lines, fills, grid and dots, at `width` by `height`.
fn scene(
    graph: &MetricGraph,
    tokens: &crate::theme::Tokens,
    width: f32,
    height: f32,
    inspected: Option<f64>,
) -> String {
    let detailed = graph.detailed;
    let inset = if detailed { 3.0 } else { 1.0 };
    let baseline = height - inset;
    let x = |at: f64| ((at - graph.end + graph.duration) / graph.duration) as f32 * width;
    let y =
        |value: f64| baseline - (value / graph.maximum).min(1.0) as f32 * (height - inset * 2.0);
    let mut defs = String::new();
    let mut body = String::new();
    if detailed {
        let divider = DeskPaint::BarDivider.color(tokens);
        for fraction in [0.0, 0.5, 1.0] {
            let at = svg_num(y(graph.maximum * fraction));
            let _ = write!(
                body,
                r##"<path d="M0 {at}L{} {at}" fill="none" stroke="#{:02x}{:02x}{:02x}" stroke-opacity="{}" stroke-width="1"/>"##,
                svg_num(width),
                divider.r(),
                divider.g(),
                divider.b(),
                svg_num(f32::from(divider.a()) / 255.0),
            );
        }
    }
    for (index, series) in graph.series.iter().enumerate() {
        let windowed = graph_window(&series.points, graph.end, graph.duration);
        let colour = series.ink.color(tokens);
        let hex = format!("#{:02x}{:02x}{:02x}", colour.r(), colour.g(), colour.b());
        for segment in graph_segments(&windowed) {
            if series.fill && segment.len() > 1 {
                let id = format!("f{index}");
                defs.push_str(&linear_gradient_user_space(
                    &id,
                    height,
                    &[(0.0, &hex, 0.22), (1.0, &hex, 0.02)],
                ));
                let mut path = format!("M{} {}", svg_num(x(segment[0].0)), svg_num(baseline));
                for (at, value) in &segment {
                    let _ = write!(path, "L{} {}", svg_num(x(*at)), svg_num(y(*value)));
                }
                let _ = write!(
                    path,
                    "L{} {}Z",
                    svg_num(x(segment[segment.len() - 1].0)),
                    svg_num(baseline)
                );
                let _ = write!(body, r#"<path d="{path}" fill="url(#{id})"/>"#);
            }
            let mut line = String::new();
            for (position, (at, value)) in segment.iter().enumerate() {
                let _ = write!(
                    line,
                    "{}{} {}",
                    if position == 0 { "M" } else { "L" },
                    svg_num(x(*at)),
                    svg_num(y(*value))
                );
            }
            let _ = write!(
                body,
                r#"<path d="{line}" fill="none" stroke="{hex}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,
                if detailed { "1.8" } else { "1.3" }
            );
        }
        // The dot is at the inspected point, else at the newest one.
        let dot = match inspected {
            Some(at) => windowed.iter().find(|(time, _)| (*time - at).abs() < 0.5),
            None => windowed.last(),
        };
        if let Some((at, value)) = dot.and_then(|(at, value)| valid(*value).map(|v| (at, v))) {
            let _ = write!(
                body,
                r#"<circle cx="{}" cy="{}" r="{}" fill="{hex}"/>"#,
                svg_num(x(*at)),
                svg_num(y(value)),
                if detailed { "3" } else { "1.7" }
            );
        }
    }
    if let Some(at) = inspected {
        let muted = DeskPaint::Muted.color(tokens);
        let _ = write!(
            body,
            r##"<path d="M{0} 0L{0} {1}" fill="none" stroke="#{2:02x}{3:02x}{4:02x}" stroke-opacity="0.45" stroke-width="1"/>"##,
            svg_num(x(at)),
            svg_num(height),
            muted.r(),
            muted.g(),
            muted.b()
        );
    }
    let (w, h) = (svg_num(width), svg_num(height));
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><defs>{defs}</defs>{body}</svg>"#
    )
}

impl Component for MetricGraph {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut measured = use_state(|| 0.0_f32);
        let mut pointer = use_state(|| None::<f32>);
        let width = self.width.unwrap_or_else(&*measured);
        let inspected = if self.detailed && width > 0.0 {
            pointer().and_then(|x| {
                let first = self.series.first()?;
                let windowed = graph_window(&first.points, self.end, self.duration);
                let at = self.end - self.duration
                    + f64::from(x) / f64::from(width.max(1.0)) * self.duration;
                graph_nearest(&windowed, at)
            })
        } else {
            None
        };
        let on_inspect = self.on_inspect.clone();
        use_side_effect_with_deps(&inspected.map(f64::to_bits), move |bits: &Option<u64>| {
            if let Some(on_inspect) = &on_inspect {
                on_inspect.call(bits.map(f64::from_bits));
            }
        });
        let collecting = self.detailed
            && self.series.first().is_none_or(|series| {
                graph_window(&series.points, self.end, self.duration).len() < 2
            });
        let picture: Element = if width > 0.0 {
            let svg = scene(self, &tokens, width, self.height, inspected);
            // Rasterised on a worker: a graph is a new picture every reading, and making one here is milliseconds of the
            // plugin thread (a popup of sixteen was 183 ms). The last picture stays up until the new one lands, and each
            // goes as soon as nothing shows it, since none is ever drawn twice.
            //
            // The colour is given, though the scene has no `currentColor`: a viewer without one reads the text colour it
            // inherits once its first layout is done, and the colour is part of the picture's key, so the picture was made
            // twice at start, once without a colour and once with the inherited one.
            SvgViewer::new((svg.clone(), Bytes::from(svg)))
                .async_rasterization(true)
                .show_loader(false)
                .keep_previous(true)
                // ui-lint: allow(the raster's fixed fill colour, part of the picture's key; the scene draws its own colours)
                .color(Color::BLACK)
                .asset_age(AssetAge::zero())
                .width(Size::px(width))
                .height(Size::px(self.height))
                .into_element()
        } else {
            rect().into_element()
        };
        let hint = TextStyle {
            size: TextSize::Dense,
            ink: crate::typography::Ink::Desk(DeskPaint::Muted),
            ..DESK_TEXT
        };
        let detailed = self.detailed;
        rect()
            .component("MetricGraph")
            .a11y_role(AccessibilityRole::Image)
            .tw(&tokens, &[clip()])
            .height(Size::px(self.height))
            .maybe(self.width.is_some(), |graph| graph.width(Size::px(width)))
            .maybe(self.width.is_none(), |graph| graph.width(Size::fill()))
            .on_sized(move |event: Event<SizedEventData>| {
                measured.set_if_modified(event.area.width())
            })
            .maybe(detailed, |graph| {
                graph
                    .on_pointer_move(move |event: Event<PointerEventData>| {
                        pointer.set_if_modified(Some(event.element_location().x as f32));
                    })
                    .on_pointer_enter(move |event: Event<PointerEventData>| {
                        pointer.set_if_modified(Some(event.element_location().x as f32));
                    })
                    .on_pointer_leave(move |_| pointer.set_if_modified(None))
            })
            .child(picture)
            .maybe_child(collecting.then(|| {
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::fill())
                    .height(Size::fill())
                    .tw(&tokens, &[center()])
                    .child(hint.label(&tokens, crate::tr!("ui-desk-graph-collecting")))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(values: &[(f64, Option<f64>)]) -> Vec<(f64, Option<f64>)> {
        values.to_vec()
    }

    #[test]
    fn a_missing_value_and_a_long_gap_end_a_segment() {
        let data = points(&[
            (0.0, Some(1.0)),
            (2000.0, Some(2.0)),
            (4000.0, None),
            (6000.0, Some(3.0)),
            (20_000.0, Some(4.0)),
        ]);
        let runs = graph_segments(&data);
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0], [(0.0, 1.0), (2000.0, 2.0)]);
        assert_eq!(runs[1], [(6000.0, 3.0)]);
        assert_eq!(runs[2], [(20_000.0, 4.0)]);
    }

    #[test]
    fn a_negative_or_not_a_number_value_is_not_plotted() {
        let data = points(&[
            (0.0, Some(-1.0)),
            (1000.0, Some(f64::NAN)),
            (2000.0, Some(5.0)),
        ]);
        assert_eq!(graph_segments(&data), [vec![(2000.0, 5.0)]]);
    }

    #[test]
    fn the_window_keeps_what_is_inside_it() {
        let data = points(&[
            (0.0, Some(1.0)),
            (50_000.0, Some(2.0)),
            (70_000.0, Some(3.0)),
        ]);
        assert_eq!(graph_window(&data, 60_000.0, 60_000.0).len(), 2);
        assert_eq!(graph_window(&data, 60_000.0, 5_000.0).len(), 0);
    }

    #[test]
    fn the_pointer_inspects_the_nearest_point_within_two_and_a_half_seconds() {
        let data = points(&[(0.0, Some(1.0)), (5000.0, Some(2.0))]);
        assert_eq!(graph_nearest(&data, 1000.0), Some(0.0));
        assert_eq!(graph_nearest(&data, 3000.0), Some(5000.0));
        assert_eq!(graph_nearest(&points(&[(0.0, Some(1.0))]), 10_000.0), None);
    }

    #[test]
    fn a_rate_graph_scales_by_powers_of_two_from_1024() {
        assert_eq!(rate_maximum(&[&points(&[(0.0, Some(10.0))])]), 1024.0);
        assert_eq!(rate_maximum(&[&points(&[(0.0, Some(1025.0))])]), 2048.0);
        assert_eq!(
            rate_maximum(&[
                &points(&[(0.0, Some(10.0))]),
                &points(&[(0.0, Some(3000.0))])
            ]),
            4096.0
        );
    }
}
