//! The readouts of the bar's system monitor pill: the caption, the value in digits that roll, and the last minute as a sparkline
//! (`SystemMetrics.qml`: `Readout` and the grid that holds them).
//!
//! They are views of numbers and words that the caller has already worked out: the top bar and the lock screen both read the
//! status daemon's feed, write each monitor's value and choose its scale in one place (`bingux-statusd-client`), and give the
//! result here. Put [`metric_readouts`] in a [`pill`](super::pill) to make the bar's pill, with 16 px of padding each side and
//! 12 px between its children.

use std::rc::Rc;

use freya::prelude::*;

use super::graph::{GraphSeries, graph_peak, graph_window, metric_graph, rate_maximum};
use crate::component::ComponentName;
use crate::controls::path_label::text_width;
use crate::motion::animated_number;
use crate::style::*;
use crate::surface::tokens_now;
use crate::typography::TextStyle;

/// The caption, the value and the graph are 12 px semibold with tabular digits (`SystemMetrics.qml:239-247`).
const READOUT_STYLE: TextStyle = TextStyle {
    tabular: true,
    ..DESK_SMALL_STRONG
};
/// A readout's height (`SystemMetrics.qml:200`).
const READOUT_HEIGHT: f32 = 14.0;
/// The room between the caption and the value (`SystemMetrics.qml:268`).
const CAPTION_GAP: f32 = 4.0;
/// The room between the value and the graph (`SystemMetrics.qml:200`).
const VALUE_GAP: f32 = 6.0;
/// The graph's size (`SystemMetrics.qml:285-295`).
const GRAPH_WIDTH: f32 = 42.0;
const GRAPH_HEIGHT: f32 = 12.0;
/// The room between two columns of readouts (`SystemMetrics.qml:182`).
const COLUMN_GAP: Space = Space::new(14.0, 14.0);
/// The time a sparkline covers (`SystemMetrics.qml:290`).
const GRAPH_SPAN_MS: f64 = 60_000.0;

/// How the top of a readout's graph is chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MetricScale {
    /// A fixed top: percentages and the temperature.
    Fixed(f64),
    /// At least this, and the peak of the last minute when that is higher: the load.
    AtLeast(f64),
    /// The next power of two above the peak of the last minute, at least 1024: the rates.
    Rate,
}

/// One readout of the pill.
#[derive(Clone, Debug, PartialEq)]
pub struct MetricReadout {
    /// What it is of: `CPU`, `RAM`, an arrow.
    pub caption: String,
    /// The value as written, or a dash while there is none.
    pub value: String,
    /// The widest the value can be written: the room kept for it, so that the pill does not change width as the number moves.
    pub reserved: String,
    /// The value as a number, the decimals it shows and the unit after it, for digits that roll; `None` for a value that is no
    /// number (a dash).
    pub number: Option<(f64, usize, String)>,
    /// `(time in ms, value)`, oldest first: what the graph plots.
    pub points: Rc<Vec<(f64, Option<f64>)>>,
    /// The time the graph ends at, in the same milliseconds as `points`.
    pub end: f64,
    /// Whether there is enough history to draw the graph.
    pub graph: bool,
    pub scale: MetricScale,
    /// The line is in the accent colour and not the text colour.
    pub accent: bool,
}

/// How wide a readout is: the caption, the room kept for the value, and the graph with the room before it. The top bar needs it
/// to decide what overflows before it draws.
pub fn metric_readout_width(caption: &str, reserved: &str) -> f32 {
    let caption = text_width(caption, READOUT_STYLE);
    let value = text_width(reserved, READOUT_STYLE);
    (caption + CAPTION_GAP + value + VALUE_GAP + GRAPH_WIDTH).ceil()
}

fn readout_view(readout: &MetricReadout) -> Element {
    let tokens = tokens_now();
    let caption_w = text_width(&readout.caption, READOUT_STYLE);
    let value_w = text_width(&readout.reserved, READOUT_STYLE)
        .max(text_width(&readout.value, READOUT_STYLE))
        .ceil();
    let total = metric_readout_width(&readout.caption, &readout.reserved)
        .max(caption_w + CAPTION_GAP + value_w + VALUE_GAP + GRAPH_WIDTH);
    let windowed = graph_window(&readout.points, readout.end, GRAPH_SPAN_MS);
    let maximum = match readout.scale {
        MetricScale::Fixed(top) => top,
        MetricScale::AtLeast(floor) => floor.max(graph_peak(&windowed)),
        MetricScale::Rate => rate_maximum(&[&windowed]),
    };
    let ink = if readout.accent {
        Paint::Accent
    } else {
        Paint::Desk(DeskPaint::Text)
    };
    let value: Element = match &readout.number {
        Some((number, decimals, suffix)) => animated_number(*number)
            .decimals(*decimals)
            .suffix(suffix.clone())
            .style(READOUT_STYLE)
            .silent()
            .into_element(),
        None => READOUT_STYLE
            .label(&tokens, readout.value.clone())
            .into_element(),
    };
    rect()
        .component("MetricReadout")
        .width(Size::px(total))
        .height(Size::px(READOUT_HEIGHT))
        .tw(&tokens, &[flex_row(), items(Align::Center)])
        .child(READOUT_STYLE.label(&tokens, readout.caption.clone()))
        .child(
            rect()
                .tw(&tokens, &[ml(S1)])
                .width(Size::px(value_w))
                .child(value),
        )
        .child(rect().width(Size::px(
            (total - caption_w - CAPTION_GAP - value_w - GRAPH_WIDTH).max(0.0),
        )))
        .child(
            rect()
                .width(Size::px(GRAPH_WIDTH))
                .height(Size::px(GRAPH_HEIGHT))
                .maybe_child(readout.graph.then(|| {
                    metric_graph([GraphSeries::new(Rc::clone(&readout.points))
                        .ink(ink)
                        .filled()])
                    .end(readout.end)
                    .duration(GRAPH_SPAN_MS)
                    .maximum(maximum)
                    .height(GRAPH_HEIGHT)
                    .width(GRAPH_WIDTH)
                    .into_element()
                })),
        )
        .into_element()
}

/// The pill's content: `readouts` two to a column, the columns 14 px apart (`SystemMetrics.qml:181-206`). Call it while a
/// component renders: it reads the theme the tree is drawn in.
pub fn metric_readouts(readouts: &[MetricReadout]) -> Element {
    let tokens = tokens_now();
    let columns = readouts.chunks(2).enumerate().map(|(index, pair)| {
        rect()
            .component("MetricColumn")
            .tw(&tokens, &[flex_col()])
            .maybe(index > 0, |column| column.tw(&tokens, &[ml(COLUMN_GAP)]))
            .children(pair.iter().map(readout_view))
            .into_element()
    });
    rect()
        .component("MetricReadouts")
        .tw(&tokens, &[flex_row(), items(Align::Center)])
        .children(columns)
        .into_element()
}
