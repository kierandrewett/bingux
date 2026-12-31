//! The layouts a window can tile to and the regions a drag can drop on (`SnapLayouts.js`).
//!
//! A layout is a list of tiles, each a share of the work area. A region is a place on the screen where a drop tiles the window
//! (`hit`) and the rectangle the window then gets (`target`).

use serde_json::Value;

/// A rectangle in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Whether the point is in the rectangle (the right and bottom edges are outside, as `SnapLayouts.contains` has it).
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    /// The part of `self` that lies in `other`, or `None` when nothing does.
    pub fn clipped(&self, other: &Rect) -> Option<Rect> {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        (right > left && bottom > top).then(|| Rect::new(left, top, right - left, bottom - top))
    }
}

/// A share of the work area: each number is a fraction from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A named list of tiles.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub id: String,
    pub tiles: Vec<Tile>,
}

const MOST_LAYOUTS: usize = 12;
const MOST_TILES: usize = 12;

/// The layouts a person has until they choose their own.
pub fn defaults() -> Vec<Layout> {
    let tile = |x: f64, y: f64, width: f64, height: f64| Tile {
        x,
        y,
        width,
        height,
    };
    vec![
        Layout {
            id: "Halves".into(),
            tiles: vec![tile(0.0, 0.0, 0.5, 1.0), tile(0.5, 0.0, 0.5, 1.0)],
        },
        Layout {
            id: "Wide right".into(),
            tiles: vec![
                tile(0.0, 0.0, 1.0 / 3.0, 1.0),
                tile(1.0 / 3.0, 0.0, 2.0 / 3.0, 1.0),
            ],
        },
        Layout {
            id: "Thirds".into(),
            tiles: (0..3)
                .map(|i| tile(f64::from(i) / 3.0, 0.0, 1.0 / 3.0, 1.0))
                .collect(),
        },
        Layout {
            id: "Quarters".into(),
            tiles: (0..4)
                .map(|i| tile(f64::from(i % 2) / 2.0, f64::from(i / 2) / 2.0, 0.5, 0.5))
                .collect(),
        },
        Layout {
            id: "Focus".into(),
            tiles: vec![
                tile(0.0, 0.0, 0.25, 1.0),
                tile(0.25, 0.0, 0.5, 1.0),
                tile(0.75, 0.0, 0.25, 1.0),
            ],
        },
    ]
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key)?.as_f64().filter(|number| number.is_finite())
}

/// Reads layouts from JSON text (the `layouts` key of `snapping.ini`): at most twelve layouts of at most twelve tiles, each tile
/// inside the area. `None` when the text is not such a list (`SnapLayouts.valid`).
pub fn parse(text: &str) -> Option<Vec<Layout>> {
    let list: Value = serde_json::from_str(text).ok()?;
    let list = list
        .as_array()
        .filter(|list| !list.is_empty() && list.len() <= MOST_LAYOUTS)?;
    let mut layouts = Vec::with_capacity(list.len());
    for (index, layout) in list.iter().enumerate() {
        let tiles = layout
            .get("tiles")?
            .as_array()
            .filter(|tiles| !tiles.is_empty() && tiles.len() <= MOST_TILES)?;
        let mut kept = Vec::with_capacity(tiles.len());
        for tile in tiles {
            let tile = Tile {
                x: number(tile, "x")?,
                y: number(tile, "y")?,
                width: number(tile, "width")?,
                height: number(tile, "height")?,
            };
            if tile.x < 0.0
                || tile.y < 0.0
                || tile.width <= 0.0
                || tile.height <= 0.0
                || tile.x + tile.width > 1.001
                || tile.y + tile.height > 1.001
            {
                return None;
            }
            kept.push(tile);
        }
        let id = layout
            .get("id")
            .and_then(Value::as_str)
            .map_or_else(|| format!("Layout {}", index + 1), str::to_owned);
        layouts.push(Layout { id, tiles: kept });
    }
    Some(layouts)
}

/// The gaps between tiles and to the edge of the work area, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gaps {
    pub inner: f64,
    pub outer: f64,
}

/// What a tile is in the work area: the rectangle the window gets, in pixels (`SnapLayouts.target`).
pub fn target(tile: &Tile, area: &Rect, gaps: Gaps) -> Rect {
    let left = (area.x
        + tile.x * area.width
        + if tile.x < 0.001 {
            gaps.outer
        } else {
            gaps.inner / 2.0
        })
    .round();
    let top = (area.y
        + tile.y * area.height
        + if tile.y < 0.001 {
            gaps.outer
        } else {
            gaps.inner / 2.0
        })
    .round();
    let right = (area.x + (tile.x + tile.width).min(1.0) * area.width
        - if tile.x + tile.width > 0.999 {
            gaps.outer
        } else {
            gaps.inner / 2.0
        })
    .round();
    let bottom = (area.y + (tile.y + tile.height).min(1.0) * area.height
        - if tile.y + tile.height > 0.999 {
            gaps.outer
        } else {
            gaps.inner / 2.0
        })
    .round();
    Rect::new(left, top, (right - left).max(1.0), (bottom - top).max(1.0))
}

/// What a drop does in a region.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// Tiles the window to this tile of the work area.
    Tile(Tile),
    /// Maximises it.
    Maximise,
}

/// A place on the screen that a drop tiles the window for.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// `edge:top-left`, `0:1` (layout 0, tile 1).
    pub id: String,
    /// The layout it belongs to, or `None` for an edge.
    pub layout: Option<usize>,
    /// Where the pointer must be for the region to be chosen.
    pub hit: Rect,
    /// What the window gets.
    pub place: Place,
    /// The rectangle the window ends in and the preview shows.
    pub target: Rect,
}

/// The edges of the monitor: physical edges stay reachable beyond the bars, and what they tile to is the work area. Published at
/// the start of a drag so a fast drop does not depend on a last-moment round trip (`SnapLayouts.edgeRegions`).
pub fn edge_regions(monitor: &Rect, area: &Rect, gaps: Gaps) -> Vec<Region> {
    let band = 28.0_f64.min(monitor.width / 8.0).min(monitor.height / 8.0);
    let corner = 120.0_f64.min(monitor.width / 4.0).min(monitor.height / 4.0);
    let mut list = Vec::new();
    for right in [false, true] {
        for bottom in [false, true] {
            let tile = Tile {
                x: if right { 0.5 } else { 0.0 },
                y: if bottom { 0.5 } else { 0.0 },
                width: 0.5,
                height: 0.5,
            };
            let name = format!(
                "edge:{}-{}",
                if bottom { "bottom" } else { "top" },
                if right { "right" } else { "left" }
            );
            let target = target(&tile, area, gaps);
            let tall = Rect::new(
                monitor.x + if right { monitor.width - band } else { 0.0 },
                monitor.y + if bottom { monitor.height - corner } else { 0.0 },
                band,
                corner,
            );
            let wide = Rect::new(
                monitor.x + if right { monitor.width - corner } else { 0.0 },
                monitor.y + if bottom { monitor.height - band } else { 0.0 },
                corner,
                band,
            );
            for hit in [tall, wide] {
                list.push(Region {
                    id: name.clone(),
                    layout: None,
                    hit,
                    place: Place::Tile(tile),
                    target,
                });
            }
        }
    }
    for right in [false, true] {
        let tile = Tile {
            x: if right { 0.5 } else { 0.0 },
            y: 0.0,
            width: 0.5,
            height: 1.0,
        };
        list.push(Region {
            id: format!("edge:{}", if right { "right" } else { "left" }),
            layout: None,
            hit: Rect::new(
                monitor.x + if right { monitor.width - band } else { 0.0 },
                monitor.y + corner,
                band,
                monitor.height - corner * 2.0,
            ),
            place: Place::Tile(tile),
            target: target(&tile, area, gaps),
        });
    }
    list.push(Region {
        id: "edge:top".into(),
        layout: None,
        hit: Rect::new(
            monitor.x + corner,
            monitor.y,
            monitor.width - corner * 2.0,
            band,
        ),
        place: Place::Maximise,
        target: *area,
    });
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAPS: Gaps = Gaps {
        inner: 8.0,
        outer: 8.0,
    };

    #[test]
    fn the_defaults_are_the_five_layouts_and_are_valid() {
        let layouts = defaults();
        assert_eq!(layouts.len(), 5);
        assert_eq!(layouts[3].tiles.len(), 4);
        let text = serde_json::to_string(
            &layouts
                .iter()
                .map(|layout| {
                    serde_json::json!({
                        "id": layout.id,
                        "tiles": layout.tiles.iter().map(|t| serde_json::json!({"x": t.x, "y": t.y, "width": t.width, "height": t.height})).collect::<Vec<_>>(),
                    })
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(parse(&text), Some(layouts));
    }

    #[test]
    fn layouts_that_are_not_a_list_of_tiles_inside_the_area_are_refused() {
        assert_eq!(parse("not json"), None);
        assert_eq!(parse("[]"), None);
        assert_eq!(parse(r#"[{"id":"a","tiles":[]}]"#), None);
        assert_eq!(
            parse(r#"[{"id":"a","tiles":[{"x":0.6,"y":0,"width":0.6,"height":1}]}]"#),
            None
        );
        assert_eq!(
            parse(r#"[{"id":"a","tiles":[{"x":0,"y":0,"width":0,"height":1}]}]"#),
            None
        );
        assert!(parse(r#"[{"id":"a","tiles":[{"x":0,"y":0,"width":1,"height":1}]}]"#).is_some());
    }

    #[test]
    fn a_tile_gets_the_outer_gap_at_the_edge_of_the_area_and_half_the_inner_gap_between_tiles() {
        let area = Rect::new(0.0, 32.0, 1000.0, 700.0);
        let left = Tile {
            x: 0.0,
            y: 0.0,
            width: 0.5,
            height: 1.0,
        };
        let right = Tile {
            x: 0.5,
            y: 0.0,
            width: 0.5,
            height: 1.0,
        };
        assert_eq!(
            target(&left, &area, GAPS),
            Rect::new(8.0, 40.0, 488.0, 684.0)
        );
        assert_eq!(
            target(&right, &area, GAPS),
            Rect::new(504.0, 40.0, 488.0, 684.0)
        );
    }

    #[test]
    fn a_region_holds_the_pointer_inside_its_left_and_top_edges_only() {
        let rect = Rect::new(10.0, 10.0, 20.0, 20.0);
        assert!(rect.contains(10.0, 10.0));
        assert!(!rect.contains(30.0, 20.0));
        assert!(!rect.contains(20.0, 30.0));
        assert_eq!(
            rect.clipped(&Rect::new(0.0, 0.0, 15.0, 15.0)),
            Some(Rect::new(10.0, 10.0, 5.0, 5.0))
        );
        assert_eq!(rect.clipped(&Rect::new(40.0, 0.0, 15.0, 15.0)), None);
    }

    #[test]
    fn the_edges_tile_to_halves_and_quarters_and_the_top_maximises() {
        let monitor = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let area = Rect::new(0.0, 32.0, 1920.0, 1000.0);
        let regions = edge_regions(&monitor, &area, GAPS);
        assert_eq!(regions.len(), 4 * 2 + 2 + 1);
        let at = |x: f64, y: f64| regions.iter().find(|region| region.hit.contains(x, y));
        let left = at(2.0, 540.0).unwrap();
        assert_eq!(left.id, "edge:left");
        assert_eq!(left.target, Rect::new(8.0, 40.0, 948.0, 984.0));
        assert_eq!(at(1918.0, 540.0).unwrap().id, "edge:right");
        assert_eq!(at(960.0, 3.0).unwrap().place, Place::Maximise);
        assert_eq!(at(960.0, 3.0).unwrap().target, area);
        assert_eq!(at(2.0, 3.0).unwrap().id, "edge:top-left");
        assert_eq!(
            at(60.0, 2.0).unwrap().id,
            "edge:top-left",
            "the corner reaches along the top as well"
        );
        assert_eq!(at(1918.0, 1078.0).unwrap().id, "edge:bottom-right");
        assert!(at(960.0, 540.0).is_none());
    }
}
