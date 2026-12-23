//! The cities of the time zone page: one dot on the map for each line of `zone1970.tab`, and the extra zones `make-assets.py` adds (`assets/timezones.json`), and the map's
//! own geometry (an equirectangular Natural Earth land layer, latitude 85 to -60).

use std::sync::OnceLock;

use serde::Deserialize;

/// The map picture, from `assets/world-map.svg`.
pub const MAP_SVG: &[u8] = include_bytes!("../assets/world-map.svg");
const ZONES_JSON: &str = include_str!("../assets/timezones.json");

/// The map spans 360 degrees of longitude and 145 of latitude (85 north to 60 south).
pub const MAP_ASPECT: f32 = 360.0 / 145.0;

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Zone {
    pub zone: String,
    pub lat: f64,
    pub lon: f64,
}

impl Zone {
    /// The city: the last part of the zone, with spaces for underscores.
    pub fn city(&self) -> String {
        self.zone
            .rsplit('/')
            .next()
            .unwrap_or(&self.zone)
            .replace('_', " ")
    }

    /// The zone as it is written to a person: spaces for underscores.
    pub fn spoken(&self) -> String {
        self.zone.replace('_', " ")
    }

    /// Where the dot is on a map `width` by `height`.
    pub fn at(&self, width: f32, height: f32) -> (f32, f32) {
        (
            ((self.lon + 180.0) / 360.0) as f32 * width,
            ((85.0 - self.lat) / 145.0) as f32 * height,
        )
    }
}

/// Every zone of the page, in the file's order.
pub fn zones() -> &'static [Zone] {
    static ZONES: OnceLock<Vec<Zone>> = OnceLock::new();
    ZONES.get_or_init(|| serde_json::from_str(ZONES_JSON).unwrap_or_default())
}

/// The nearest city to a map point within `snap` px, or none; the map wraps round at its sides.
pub fn nearest(x: f32, y: f32, width: f32, height: f32, snap: f32) -> Option<usize> {
    let mut best = None;
    let mut best_distance = snap * snap;
    for (index, zone) in zones().iter().enumerate() {
        let (zx, zy) = zone.at(width, height);
        let mut dx = (zx - x).abs();
        if dx > width / 2.0 {
            dx = width - dx;
        }
        let dy = zy - y;
        let distance = dx * dx + dy * dy;
        if distance < best_distance {
            best_distance = distance;
            best = Some(index);
        }
    }
    best
}

/// The zones whose name contains `query` (ignoring case and underscores), all of them for an empty query.
pub fn matches(query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    zones()
        .iter()
        .enumerate()
        .filter(|(_, zone)| {
            needle.is_empty() || zone.zone.replace('_', " ").to_lowercase().contains(&needle)
        })
        .map(|(index, _)| index)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_holds_the_zones_with_places() {
        assert!(zones().len() > 300);
        assert!(zones().iter().any(|zone| zone.zone == "Europe/London"));
    }

    #[test]
    fn every_language_s_default_zone_is_on_the_map() {
        for choice in crate::state::LOCALES {
            assert!(
                zones().iter().any(|zone| zone.zone == choice.timezone),
                "{} has no marker for {}",
                choice.locale,
                choice.timezone
            );
        }
    }

    #[test]
    fn a_zone_is_named_for_its_city() {
        let zone = zones()
            .iter()
            .find(|zone| zone.zone == "America/Sao_Paulo")
            .unwrap();
        assert_eq!(zone.city(), "Sao Paulo");
        assert_eq!(zone.spoken(), "America/Sao Paulo");
    }

    #[test]
    fn the_nearest_city_is_snapped_to_and_none_is_far_away() {
        let tokyo = zones()
            .iter()
            .find(|zone| zone.zone == "Asia/Tokyo")
            .unwrap();
        let (x, y) = tokyo.at(720.0, 290.0);
        let found = nearest(x + 5.0, y - 4.0, 720.0, 290.0, 56.0).map(|i| zones()[i].zone.clone());
        assert_eq!(found.as_deref(), Some("Asia/Tokyo"));
        assert_eq!(nearest(0.0, 0.0, 720.0, 290.0, 4.0), None);
    }

    #[test]
    fn a_search_matches_the_zone_name_without_underscores() {
        let found = matches("new york");
        assert_eq!(found.len(), 1);
        assert_eq!(zones()[found[0]].zone, "America/New_York");
        assert_eq!(matches("").len(), zones().len());
    }
}
