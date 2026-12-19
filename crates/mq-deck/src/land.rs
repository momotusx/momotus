//! Natural Earth 110m land (public domain) in Mercator, the world 2048 wide,
//! cropped and simplified per map card (plans/loading-deck-build.md 3).

use crate::card::{DeckMap, DeckPoint};

/// data/land.bin, written by data/land.py: rings of a u16 point count and
/// u16 x, y pairs, little-endian.
static LAND: &[u8] = include_bytes!("../data/land.bin");

/// A map card's JSON stays under this: the snapshot carrying it is pushed
/// every second during a start.
pub const MAX_JSON: usize = 4096;

/// A map of `points` (lat, lon, label, main): the view box fitted around
/// them, the land cropped to it, at most 4 KB as JSON.
pub fn map(points: &[(f64, f64, Option<String>, bool)], route: bool) -> Option<DeckMap> {
    if points.is_empty() {
        return None;
    }
    let xy: Vec<(f64, f64)> = points.iter().map(|p| project(p.0, p.1)).collect();
    let (x0, x1) = bounds(xy.iter().map(|p| p.0));
    let (y0, y1) = bounds(xy.iter().map(|p| p.1));
    // The mock's frame (deck.html mapSvg): a margin around the points, at
    // least 420 wide, always 2:1.
    let mut w = (x1 - x0 + 160.0).max(420.0);
    let h = (y1 - y0 + 120.0).max(w / 2.0);
    w = w.max(h * 2.0);
    let h = w / 2.0;
    let (vx, vy) = ((x0 + x1 - w) / 2.0, (y0 + y1 - h) / 2.0);
    let mut out = DeckMap {
        x: vx.round() as i32,
        y: vy.round() as i32,
        w: w.round() as i32,
        h: h.round() as i32,
        land: Vec::new(),
        points: points
            .iter()
            .zip(&xy)
            .map(|(p, &(x, y))| DeckPoint {
                x: x.round() as i32,
                y: y.round() as i32,
                label: p.2.clone(),
                main: p.3,
            })
            .collect(),
        route,
    };
    // Coarser until it fits; past the frame's own width the land goes.
    let mut tolerance = w / 400.0;
    while tolerance < w {
        out.land = land(vx, vy, w, h, tolerance);
        if json_len(&out) <= MAX_JSON {
            return Some(out);
        }
        tolerance *= 1.5;
    }
    out.land.clear();
    Some(out)
}

/// Mercator x and y for a latitude and longitude, the world 2048 wide.
pub fn project(lat: f64, lon: f64) -> (f64, f64) {
    let x = (lon + 180.0) / 360.0 * 2048.0;
    let phi = lat.clamp(-85.0, 85.0).to_radians();
    let y = (1.0 - (phi.tan() + 1.0 / phi.cos()).ln() / std::f64::consts::PI) / 2.0 * 2048.0;
    (x, y)
}

/// The map's size on the wire.
pub fn json_len(map: &DeckMap) -> usize {
    serde_json::to_vec(map).map_or(usize::MAX, |v| v.len())
}

fn bounds(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
}

/// Every land ring cut to the view box, thinned to points `tolerance`
/// apart, as flat integer `x, y, ...` rings.
// ponytail: no wrap at the antimeridian; a map spanning it shows one side.
fn land(vx: f64, vy: f64, w: f64, h: f64, tolerance: f64) -> Vec<Vec<i32>> {
    let mut out = Vec::new();
    for ring in rings() {
        let cut = clip(ring, (vx, vy, vx + w, vy + h));
        let mut flat: Vec<i32> = Vec::new();
        let mut last: Option<(f64, f64)> = None;
        for p in cut {
            if last.is_some_and(|l| (p.0 - l.0).hypot(p.1 - l.1) < tolerance) {
                continue;
            }
            last = Some(p);
            flat.extend([p.0.round() as i32, p.1.round() as i32]);
        }
        if flat.len() >= 6 {
            out.push(flat);
        }
    }
    out
}

fn rings() -> impl Iterator<Item = Vec<(f64, f64)>> {
    let word = |at: usize| u16::from_le_bytes([LAND[at], LAND[at + 1]]) as usize;
    let mut at = 0;
    std::iter::from_fn(move || {
        if at + 2 > LAND.len() {
            return None;
        }
        let n = word(at);
        at += 2;
        let ring = (0..n)
            .map(|i| (word(at + i * 4) as f64, word(at + i * 4 + 2) as f64))
            .collect();
        at += n * 4;
        Some(ring)
    })
}

/// Sutherland-Hodgman: the polygon cut to the box, edge by edge. A ring that
/// crosses the box keeps the stretch of the box's edge between, which fills
/// the same as the land beyond.
fn clip(mut ring: Vec<(f64, f64)>, (x0, y0, x1, y1): (f64, f64, f64, f64)) -> Vec<(f64, f64)> {
    // (axis: 0 for x, 1 for y; the edge's value; inside is above it)
    for (axis, v, above) in [(0, x0, true), (0, x1, false), (1, y0, true), (1, y1, false)] {
        let Some(&last) = ring.last() else { break };
        let at = |p: (f64, f64)| if axis == 0 { p.0 } else { p.1 };
        let inside = |p: (f64, f64)| if above { at(p) >= v } else { at(p) <= v };
        let cross = |a: (f64, f64), b: (f64, f64)| {
            let t = (v - at(a)) / (at(b) - at(a));
            if axis == 0 {
                (v, a.1 + t * (b.1 - a.1))
            } else {
                (a.0 + t * (b.0 - a.0), v)
            }
        };
        let mut out = Vec::with_capacity(ring.len());
        let mut prev = last;
        for &p in &ring {
            match (inside(p), inside(prev)) {
                (true, true) => out.push(p),
                (true, false) => out.extend([cross(prev, p), p]),
                (false, true) => out.push(cross(prev, p)),
                (false, false) => {}
            }
            prev = p;
        }
        ring = out;
    }
    ring
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_land_decodes() {
        let rings: Vec<_> = rings().collect();
        assert_eq!(rings.len(), 128);
        assert!(rings.iter().all(|r| r.len() >= 3));
        assert!(
            rings
                .iter()
                .flatten()
                .all(|p| p.0 <= 2048.0 && p.1 <= 2048.0)
        );
    }

    #[test]
    fn one_point_is_framed_at_least_420_wide() {
        let m = map(&[(35.08, -106.65, Some("Albuquerque".into()), true)], false).unwrap();
        assert_eq!((m.w, m.h), (420, 210));
        let p = &m.points[0];
        assert!(p.x > m.x && p.x < m.x + m.w && p.y > m.y && p.y < m.y + m.h);
        assert!(!m.land.is_empty(), "North America is in the frame");
        for ring in &m.land {
            for xy in ring.chunks(2) {
                assert!(xy[0] >= m.x - 1 && xy[0] <= m.x + m.w + 1);
                assert!(xy[1] >= m.y - 1 && xy[1] <= m.y + m.h + 1);
            }
        }
    }

    #[test]
    fn every_map_stays_under_4_kb() {
        let sets = [
            vec![
                (34.05, -118.24),
                (39.83, -98.58),
                (61.0, 15.0),
                (56.0, 10.0),
                (51.0, 10.0),
            ],
            vec![
                (34.05, -118.24),
                (35.68, 139.69),
                (-33.87, 151.21),
                (51.5, -0.12),
                (-23.5, -46.6),
            ],
            vec![(47.0, 2.0), (51.0, 10.0), (39.83, -98.58), (35.84, 103.45)],
            vec![(40.71, -74.0)],
            vec![(80.0, -170.0), (-60.0, 170.0)],
        ];
        for set in sets {
            let points: Vec<_> = set
                .iter()
                .enumerate()
                .map(|(i, &(lat, lon))| (lat, lon, Some(format!("Filmed in place {i}")), i == 0))
                .collect();
            let m = map(&points, true).unwrap();
            assert!(json_len(&m) <= MAX_JSON, "{} bytes", json_len(&m));
            assert!(!m.land.is_empty());
        }
    }

    #[test]
    fn clip_keeps_a_square_inside_and_cuts_one_across() {
        let square = vec![(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)];
        assert_eq!(clip(square.clone(), (0.0, 0.0, 10.0, 10.0)), square);
        let cut = clip(square, (2.0, 0.0, 10.0, 10.0));
        assert!(cut.iter().all(|p| p.0 >= 2.0));
        assert_eq!(cut.len(), 4);
        let away = vec![(20.0, 20.0), (21.0, 20.0), (21.0, 21.0)];
        assert!(clip(away, (0.0, 0.0, 10.0, 10.0)).is_empty());
    }
}
