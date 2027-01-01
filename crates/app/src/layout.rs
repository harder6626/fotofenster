//! Anordnung der Fotos eines Monats: gleich hohe Reihen, nach Tagen gruppiert.

use immich_cache::Photo;

use crate::dates;

pub const GAP: f32 = 3.0;
pub const MONTH_HEADER: f32 = 52.0;
pub const DAY_HEADER: f32 = 34.0;
const BLOCK_GAP: f32 = 14.0;
/// Platz für die Tages-Überschrift, auch wenn nur ein schmales Foto darunter liegt.
const MIN_BLOCK: f32 = 130.0;

#[derive(Debug, Clone, Copy)]
pub struct Tile {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub struct Day {
    pub x: f32,
    pub y: f32,
    pub title: String,
}

pub struct Layout {
    /// Gleiche Reihenfolge wie die Fotos; `y` fällt nie.
    pub tiles: Vec<Tile>,
    pub days: Vec<Day>,
    pub height: f32,
}

impl Layout {
    pub fn new(photos: &[Photo], width: f32, row_height: f32) -> Self {
        let mut tiles = Vec::with_capacity(photos.len());
        let mut days = Vec::new();
        let mut y = MONTH_HEADER;
        // Laufende Zeile aus kurzen Tagen, die nebeneinander passen.
        let mut line_x = 0.0;
        let mut line_bottom = y;

        for day in photos.chunk_by(|a, b| dates::day_of(a.local_time) == dates::day_of(b.local_time)) {
            let natural = day.iter().map(|p| p.ratio * row_height + GAP).sum::<f32>() - GAP;
            let short = natural <= width;
            if !short || line_x + natural.max(MIN_BLOCK) > width {
                y = line_bottom;
                line_x = 0.0;
            }
            days.push(Day { x: line_x, y, title: dates::day_title(dates::day_of(day[0].local_time)) });
            let top = y + DAY_HEADER;
            if short {
                let mut x = line_x;
                for p in day {
                    let w = p.ratio * row_height;
                    tiles.push(Tile { x, y: top, w, h: row_height });
                    x += w + GAP;
                }
                line_x += natural.max(MIN_BLOCK) + BLOCK_GAP;
                line_bottom = top + row_height + GAP;
            } else {
                y = justify(day, top, width, row_height, &mut tiles);
                line_x = 0.0;
                line_bottom = y;
            }
        }
        Self { tiles, days, height: line_bottom + BLOCK_GAP }
    }
}

impl Layout {
    /// Ohne Tage, in der gegebenen Reihenfolge, unterhalb von `top`.
    pub fn flat(photos: &[Photo], top: f32, width: f32, row_height: f32) -> Self {
        let mut tiles = Vec::with_capacity(photos.len());
        let height = justify(photos, top, width, row_height, &mut tiles) + BLOCK_GAP;
        Self { tiles, days: Vec::new(), height }
    }
}

/// Füllt Reihen auf volle Breite; die letzte bleibt linksbündig. Gibt die Unterkante zurück.
fn justify(photos: &[Photo], mut y: f32, width: f32, row_height: f32, out: &mut Vec<Tile>) -> f32 {
    let mut start = 0;
    while start < photos.len() {
        let mut sum = 0.0;
        let mut end = start;
        let mut full = false;
        while end < photos.len() && !full {
            sum += photos[end].ratio;
            end += 1;
            full = sum * row_height + GAP * (end - start - 1) as f32 >= width;
        }
        let gaps = GAP * (end - start - 1) as f32;
        let h = if full { (width - gaps).max(1.0) / sum } else { row_height };
        let mut x = 0.0;
        for p in &photos[start..end] {
            let w = p.ratio * h;
            out.push(Tile { x, y, w, h });
            x += w + GAP;
        }
        y += h + GAP;
        start = end;
    }
    y
}

/// Geschätzte Höhe für noch nicht geladene Monate.
pub fn estimate(count: u32, width: f32, row_height: f32) -> f32 {
    let per_row = (width / (row_height * 1.25)).max(1.0);
    let rows = (count as f32 / per_row).ceil();
    // Erfahrungswert: etwa jede zweite Reihe beginnt ein neuer Tag.
    let days = (rows / 2.0).ceil().min(31.0);
    MONTH_HEADER + rows * (row_height + GAP) + days * DAY_HEADER + BLOCK_GAP
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn photos(n: usize, per_day: usize) -> Vec<Photo> {
        (0..n)
            .map(|i| Photo {
                id: Uuid::from_u128(i as u128),
                ratio: [1.5, 0.75, 1.0, 4.0][i % 4],
                local_time: -((i / per_day) as i64) * 86_400,
                duration_ms: 0,
                stack_count: 0,
                is_video: false,
                is_favorite: false,
                is_panorama: false,
                live_video: None,
                thumbhash: vec![],
                private: false,
            })
            .collect()
    }

    #[test]
    fn tiles_fit_and_are_ordered() {
        for (n, per_day) in [(1, 1), (40, 1), (40, 3), (500, 60)] {
            for width in [300.0, 900.0, 2000.0] {
                let list = photos(n, per_day);
                let l = Layout::new(&list, width, 200.0);
                assert_eq!(l.tiles.len(), n);
                for (t, p) in l.tiles.iter().zip(&list) {
                    assert!(t.x + t.w <= width + 0.5, "zu breit: {t:?}");
                    assert!(t.y + t.h <= l.height);
                    assert!((t.w / t.h - p.ratio).abs() < 0.01);
                }
                assert!(l.tiles.windows(2).all(|w| w[0].y <= w[1].y));
                // Keine Überlappung innerhalb einer Reihe.
                assert!(l.tiles.windows(2).all(|w| w[0].y < w[1].y || w[0].x + w[0].w <= w[1].x));
            }
        }
    }
}
