//! A minimum width is a floor under the content, not an addition to it.
//!
//! An auto-width box with a minimum width is `max(minimum, content + padding)`, whether it stacks its
//! children in a row or in a column. The layout engine used to add the children to the box already
//! taken to its minimum, so a row was the minimum plus its content: a 36 px button with 12 px of
//! padding came out 12 px wider than its label and padding. These tests read the layout, not pixels.

use std::time::Duration;

use freya::prelude::*;

use crate::component::ComponentName;
use crate::controls::action_button;
use crate::inspector::snapshot::Snapshot as Tree;
use crate::snapshot::Snapshot;
use crate::style::*;
use crate::theme::provide_tokens;

/// `min_w(Dim::Box9)`.
const MINIMUM: f32 = 36.0;
/// `px(S3)` at the regular density, each side.
const PADDING: f32 = 12.0;
/// `gap(S2)`.
const GAP: f32 = 8.0;

/// An auto-width box with a minimum width, holding two boxes of fixed width.
#[derive(PartialEq)]
struct Probe {
    column: bool,
    padded: bool,
    gap: bool,
    widths: (f32, f32),
}

impl Component for Probe {
    fn render(&self) -> impl IntoElement {
        let tokens = provide_tokens();
        let leaf = |width: f32| {
            rect()
                .width(Size::px(width))
                .tw(&tokens, &[h(Dim::Dot)])
                .into_element()
        };
        rect()
            .component("MinWidthProbe")
            .tw(&tokens, &[min_w(Dim::Box9)])
            .tw(
                &tokens,
                &[if self.column { flex_col() } else { flex_row() }],
            )
            .maybe(self.padded, |probe| probe.tw(&tokens, &[px(S3)]))
            .maybe(self.gap, |probe| probe.tw(&tokens, &[gap(S2)]))
            .child(leaf(self.widths.0))
            .child(leaf(self.widths.1))
    }
}

fn layout_of(app: impl Fn() -> Element + 'static) -> Tree {
    let mut shot = Snapshot::with_scale(app, (400.0, 300.0), 1.0);
    shot.settle(Duration::from_millis(100));
    Tree::capture_headless(shot.runner(), 1.0)
}

fn width_of(tree: &Tree, component: &str) -> f32 {
    tree.nodes
        .iter()
        .find(|node| node.a11y.component.as_deref() == Some(component))
        .and_then(|node| node.area)
        .unwrap_or_else(|| panic!("no {component} in:\n{}", tree.outline()))
        .width()
}

#[test]
fn a_row_or_column_with_a_minimum_width_is_the_wider_of_it_and_its_content() {
    // Small children put the content under the minimum, large ones over it.
    for widths in [(4.0_f32, 6.0_f32), (40.0, 50.0)] {
        for column in [false, true] {
            for padded in [false, true] {
                for gap in [false, true] {
                    let tree = layout_of(move || {
                        Probe {
                            column,
                            padded,
                            gap,
                            widths,
                        }
                        .into_element()
                    });
                    let spacing = if gap { GAP } else { 0.0 };
                    let content = if column {
                        widths.0.max(widths.1)
                    } else {
                        widths.0 + widths.1 + spacing
                    };
                    let padding = if padded { 2.0 * PADDING } else { 0.0 };
                    let want = MINIMUM.max(content + padding);
                    let got = width_of(&tree, "MinWidthProbe");
                    assert!(
                        (got - want).abs() < 0.05,
                        "{} of {widths:?}, padded {padded}, gap {gap}: {got} px wide, \
                         max({MINIMUM}, {content} + {padding}) = {want}",
                        if column { "a column" } else { "a row" },
                    );
                }
            }
        }
    }
}

fn button_of(label: &'static str) -> Tree {
    layout_of(move || {
        let _ = provide_tokens();
        action_button(label, |()| {}).into_element()
    })
}

/// `ActionButton`: a 36 px minimum and 12 px of padding on a row. A long label is the label and the
/// padding (it was 12 px more), a one-letter label the minimum.
#[test]
fn an_action_button_is_its_label_and_padding_wide_or_36_px() {
    for label in ["Clear all", "Connect to the network", "I"] {
        let tree = button_of(label);
        let text = tree
            .nodes
            .iter()
            .find(|node| node.text.as_deref() == Some(label))
            .and_then(|node| node.area)
            .unwrap_or_else(|| panic!("no label {label:?} in:\n{}", tree.outline()))
            .width();
        let want = MINIMUM.max(text + 2.0 * PADDING);
        let got = width_of(&tree, "ActionButton");
        assert!(
            (got - want).abs() < 0.05,
            "{label:?}: the button is {got} px wide, its label {text}, so max({MINIMUM}, label + 24) = {want}"
        );
    }
}
