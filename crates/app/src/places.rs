//! Orte: Karte mit allen Fotos, nahe beieinander liegende zusammengefasst.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

use eframe::egui::{
    Color32, Context, CursorIcon, FontId, Id, Panel, Pos2, Rect, RichText, ScrollArea, Sense, Ui, Vec2, pos2,
    vec2,
};
use immich_api::types::Marker;
use uuid::Uuid;
use walkers::sources::OpenStreetMap;
use walkers::{HttpOptions, HttpTiles, Map, MapMemory, lat_lon};

use crate::images::{Images, Key};

/// Abstand in Punkten, ab dem Fotos einzeln erscheinen.
const CELL: f64 = 84.0;
const BUBBLE: f32 = 56.0;

pub fn osm_tiles(ctx: &Context) -> HttpTiles {
    let options = HttpOptions {
        cache: Some(crate::config::cache_dir().join("karten")),
        // OpenStreetMap verlangt, dass sich jede App mit eigenem Namen meldet.
        user_agent: concat!("Fotofenster/", env!("CARGO_PKG_VERSION"), " (macOS)").parse().ok(),
        ..HttpOptions::default()
    };
    HttpTiles::with_options(OpenStreetMap, options, ctx.clone())
}

/// OpenStreetMap verlangt diese Angabe.
pub fn attribution(ui: &Ui, map: Rect) {
    let corner = map.right_bottom();
    let text = "© OpenStreetMap-Mitwirkende".to_owned();
    let text = ui.painter().layout_no_wrap(text, FontId::proportional(11.0), Color32::BLACK);
    let back = Rect::from_min_max(corner - text.size() - vec2(8.0, 4.0), corner);
    ui.painter().rect_filled(back, 0.0, Color32::from_white_alpha(200));
    ui.painter().galley(back.min + vec2(4.0, 2.0), text, Color32::BLACK);
}

struct Cluster {
    lat: f64,
    lon: f64,
    count: usize,
    cover: Uuid,
    /// Westen, Süden, Osten, Norden
    area: [f64; 4],
    /// Name, wenn alle Fotos aus derselben Stadt sind.
    city: Option<String>,
}

struct City {
    name: String,
    count: usize,
    lat: f64,
    lon: f64,
}

pub struct Places {
    markers: Option<Arc<Vec<Marker>>>,
    cities: Vec<City>,
    clusters: (i32, Vec<Cluster>),
    tiles: Option<HttpTiles>,
    map: MapMemory,
    search: String,
}

/// Ausgewählter Bereich: Titel und Grenzen.
pub type Area = (String, [f64; 4]);

impl Default for Places {
    fn default() -> Self {
        let mut map = MapMemory::default();
        let _ = map.set_zoom(5.0);
        Self {
            markers: None,
            cities: Vec::new(),
            clusters: (i32::MIN, Vec::new()),
            tiles: None,
            map,
            search: String::new(),
        }
    }
}

impl Places {
    pub fn set_markers(&mut self, markers: Arc<Vec<Marker>>) {
        self.cities = cities(&markers);
        self.markers = Some(markers);
        self.clusters.0 = i32::MIN;
    }

    pub fn show(&mut self, ui: &mut Ui, images: &mut Images) -> Option<Area> {
        let Some(markers) = self.markers.clone() else {
            ui.centered_and_justified(|ui| ui.label("Lädt …"));
            return None;
        };
        if markers.is_empty() {
            ui.centered_and_justified(|ui| ui.label("Keine Fotos mit Ortsangabe."));
            return None;
        }
        Panel::right("staedte").resizable(false).exact_size(230.0).show(ui, |ui| self.city_list(ui));

        // Halbe Zoomstufen, damit sich die Gruppen beim Zoomen nicht ständig ändern.
        let level = (self.map.zoom() * 2.0).round() as i32;
        if self.clusters.0 != level {
            self.clusters = (level, cluster(&markers, f64::from(level) / 2.0));
        }
        let start = self.cities.first().map_or((markers[0].lat, markers[0].lon), |c| (c.lat, c.lon));
        let tiles = self.tiles.get_or_insert_with(|| osm_tiles(ui.ctx()));
        let clusters = &self.clusters.1;
        let map = Map::new(Some(tiles), &mut self.map, lat_lon(start.0, start.1));
        map.show(ui, |ui, response, projector, _| {
            let mut clicked = None;
            for c in clusters {
                let center = projector.project(lat_lon(c.lat, c.lon)).to_pos2();
                if response.rect.expand(BUBBLE).contains(center) && bubble(ui, images, c, center) {
                    let title = c.city.clone().unwrap_or_else(|| "Kartenausschnitt".into());
                    clicked = Some((title, c.area));
                }
            }
            attribution(ui, response.rect);
            clicked
        })
        .inner
    }

    fn city_list(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        ui.add(
            eframe::egui::TextEdit::singleline(&mut self.search)
                .hint_text("Ort suchen")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(6.0);
        let search = self.search.trim().to_lowercase();
        let hits: Vec<&City> =
            self.cities.iter().filter(|c| c.name.to_lowercase().contains(&search)).collect();
        let mut target = None;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, 24.0, hits.len(), |ui, rows| {
            for city in &hits[rows] {
                ui.horizontal(|ui| {
                    ui.set_height(24.0);
                    if ui.selectable_label(false, &city.name).clicked() {
                        target = Some((city.lat, city.lon));
                    }
                    ui.label(RichText::new(city.count.to_string()).weak());
                });
            }
        });
        if let Some((lat, lon)) = target {
            self.map.center_at(lat_lon(lat, lon));
            let _ = self.map.set_zoom(12.0);
        }
    }
}

fn bubble(ui: &Ui, images: &mut Images, c: &Cluster, center: Pos2) -> bool {
    let rect = Rect::from_center_size(center, Vec2::splat(BUBBLE));
    let response = ui
        .interact(rect, Id::unique(("ort", c.cover)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    let border = if response.hovered() { ui.visuals().selection.bg_fill } else { Color32::WHITE };
    painter.rect_filled(rect.expand(3.0), 9.0, border);
    let key = Key::cover(c.cover);
    match images.get(key) {
        Some(t) => {
            let uv = square(images.resolution(key));
            eframe::egui::Image::new((t, rect.size())).uv(uv).corner_radius(6.0).paint_at(ui, rect);
        }
        None => {
            painter.rect_filled(rect, 6.0, Color32::GRAY);
        }
    }
    if c.count > 1 {
        let font = FontId::proportional(12.0);
        let text = painter.layout_no_wrap(crate::thousands(c.count as u32), font, Color32::WHITE);
        let badge = Rect::from_center_size(rect.right_top(), text.size() + vec2(12.0, 5.0));
        painter.rect_filled(badge, 9.0, Color32::from_rgb(40, 90, 200));
        painter.galley(badge.min + vec2(6.0, 2.5), text, Color32::WHITE);
    }
    response.clicked()
}

/// Quadratischer Ausschnitt aus der Bildmitte.
pub fn square([w, h]: [usize; 2]) -> Rect {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let side = w.min(h);
    Rect::from_center_size(pos2(0.5, 0.5), vec2(side / w, side / h))
}

fn cities(markers: &[Marker]) -> Vec<City> {
    let mut map: HashMap<(&str, Option<&str>), City> = HashMap::new();
    for m in markers {
        let Some(name) = m.city.as_deref().filter(|c| !c.is_empty()) else { continue };
        let city = map.entry((name, m.country.as_deref())).or_insert_with(|| City {
            name: name.to_owned(),
            count: 0,
            lat: m.lat,
            lon: m.lon,
        });
        city.count += 1;
    }
    let mut list: Vec<City> = map.into_values().collect();
    list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    list
}

fn world(lat: f64, lon: f64) -> (f64, f64) {
    let lat = lat.clamp(-85.0, 85.0).to_radians();
    ((lon + 180.0) / 360.0, (1.0 - lat.tan().asinh() / PI) / 2.0)
}

/// Vereint Gruppen, die nur durch eine Feldgrenze getrennt sind und sich sonst überdecken würden.
fn join_neighbors(mut map: HashMap<(i64, i64), Cluster>, cells: f64) -> HashMap<(i64, i64), Cluster> {
    let center = |c: &Cluster| {
        let n = c.count as f64;
        let (x, y) = world(c.lat / n, c.lon / n);
        (x * cells, y * cells)
    };
    let mut keys: Vec<_> = map.iter().map(|(k, c)| (std::cmp::Reverse(c.count), *k)).collect();
    keys.sort_unstable();
    for (_, key) in keys {
        let Some(mut big) = map.remove(&key) else { continue };
        let (x, y) = center(&big);
        for near in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (key.0 + dx, key.1 + dy))) {
            let close = map.get(&near).is_some_and(|c| {
                let (cx, cy) = center(c);
                (cx - x).hypot(cy - y) < 0.7 && c.count <= big.count
            });
            if close && let Some(small) = map.remove(&near) {
                big.lat += small.lat;
                big.lon += small.lon;
                big.count += small.count;
                let ([w, s, e, n], [w2, s2, e2, n2]) = (big.area, small.area);
                big.area = [w.min(w2), s.min(s2), e.max(e2), n.max(n2)];
                if big.city != small.city {
                    big.city = None;
                }
            }
        }
        map.insert(key, big);
    }
    map
}

/// Fasst Fotos zusammen, die bei dieser Zoomstufe im selben Feld liegen.
fn cluster(markers: &[Marker], zoom: f64) -> Vec<Cluster> {
    let cells = 256.0 * zoom.exp2() / CELL;
    let mut map: HashMap<(i64, i64), Cluster> = HashMap::new();
    for m in markers {
        let (x, y) = world(m.lat, m.lon);
        let c = map.entry(((x * cells) as i64, (y * cells) as i64)).or_insert_with(|| Cluster {
            lat: 0.0,
            lon: 0.0,
            count: 0,
            cover: m.id,
            area: [m.lon, m.lat, m.lon, m.lat],
            city: m.city.clone(),
        });
        c.lat += m.lat;
        c.lon += m.lon;
        c.count += 1;
        let [w, s, e, n] = c.area;
        c.area = [w.min(m.lon), s.min(m.lat), e.max(m.lon), n.max(m.lat)];
        if c.city != m.city {
            c.city = None;
        }
    }
    let map = join_neighbors(map, cells);
    // Kleiner Rand gegen Rundung beim Server.
    const PAD: f64 = 0.0002;
    let mut list: Vec<Cluster> = map
        .into_values()
        .map(|c| {
            let n = c.count as f64;
            let [west, south, east, north] = c.area;
            let area = [
                (west - PAD).max(-180.0),
                (south - PAD).max(-90.0),
                (east + PAD).min(180.0),
                (north + PAD).min(90.0),
            ];
            Cluster { lat: c.lat / n, lon: c.lon / n, area, ..c }
        })
        .collect();
    // Feste Reihenfolge, große Gruppen liegen oben.
    list.sort_by_key(|c| (c.count, c.cover));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(n: u128, lat: f64, lon: f64, city: &str) -> Marker {
        Marker { id: Uuid::from_u128(n), lat, lon, city: Some(city.into()), country: None }
    }

    #[test]
    fn clusters_split_when_zooming_in() {
        let list = [
            marker(1, 52.51, 13.37, "Berlin"),
            marker(2, 52.52, 13.38, "Berlin"),
            marker(3, 48.13, 11.57, "München"),
        ];
        let far = cluster(&list, -2.0);
        assert_eq!(far.iter().map(|c| c.count).sum::<usize>(), 3);
        assert_eq!(far.len(), 1);
        assert!(far[0].city.is_none());
        assert_eq!(cluster(&list, 18.0).len(), 3);
        for c in cluster(&list, 8.0) {
            assert!(c.area[0] < c.lon && c.lon < c.area[2] && c.area[1] < c.lat && c.lat < c.area[3]);
        }
        assert_eq!(cities(&list)[0].name, "Berlin");
    }
}
