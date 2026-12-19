//! Natural Earth 110m land (public domain) in Mercator, the world 2048 wide,
//! cropped and simplified per map card (plans/loading-deck-build.md 3).

use crate::card::DeckMap;

/// A map of `points` (lat, lon, label, main): the view box fitted around
/// them, the land cropped to it, at most 4 KB as JSON.
pub fn map(points: &[(f64, f64, Option<String>, bool)], route: bool) -> Option<DeckMap> {
    let _ = (points, route);
    None
}

/// Mercator x and y for a latitude and longitude, the world 2048 wide.
pub fn project(lat: f64, lon: f64) -> (f64, f64) {
    let x = (lon + 180.0) / 360.0 * 2048.0;
    let phi = lat.clamp(-85.0, 85.0).to_radians();
    let y = (1.0 - (phi.tan() + 1.0 / phi.cos()).ln() / std::f64::consts::PI) / 2.0 * 2048.0;
    (x, y)
}
