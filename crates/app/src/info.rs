//! Info-Seitenleiste zum aktuellen Foto.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Image, Popup, Rect, RichText, ScrollArea, Sense,
    TextEdit, Ui, pos2, vec2,
};
use immich_api::types::{Asset, Exif, Face};
use immich_cache::Photo;
use serde_json::json;
use tokio::task::AbortHandle;
use uuid::Uuid;
use walkers::{HttpTiles, Map, MapMemory, lat_lon};

use crate::backend::{Backend, Detail};
use crate::edit::{DateWindow, PlaceWindow, TagWindow, stars};
use crate::images::{Images, Key, Kind};
use crate::people::{self, Dialog};
use crate::store::{Call, Json};
use crate::theme::{self, icon};
use crate::view::{self, Cx};
use crate::{dates, places};

const KEEP: usize = 300;
const RETRY: Duration = Duration::from_secs(10);
const FACE: f32 = 64.0;

pub struct Info {
    backend: Arc<Backend>,
    details: HashMap<Uuid, Arc<Detail>>,
    job: Option<(Uuid, AbortHandle)>,
    failed: Option<(Uuid, Instant)>,
    /// Erst beim ersten Ort anlegen, damit der Start schnell bleibt.
    tiles: Option<HttpTiles>,
    map: MapMemory,
    map_for: Option<Uuid>,
    /// Gesicht unter dem Mauszeiger, als Anteil des Fotos.
    pub highlight: Option<Rect>,
    /// Beschreibung, die gerade getippt wird.
    draft: Option<(Uuid, String)>,
}

impl Info {
    pub fn new(backend: Arc<Backend>) -> Self {
        Self {
            backend,
            details: HashMap::new(),
            job: None,
            failed: None,
            tiles: None,
            map: MapMemory::default(),
            map_for: None,
            highlight: None,
            draft: None,
        }
    }

    pub fn clear(&mut self) {
        if let Some((_, job)) = self.job.take() {
            job.abort();
        }
        self.details.clear();
        self.draft = None;
        self.tiles = None;
        self.map_for = None;
    }

    pub fn loaded(&mut self, id: Uuid, asset: Option<Arc<Detail>>) {
        if self.job.as_ref().is_some_and(|(job, _)| *job == id) {
            self.job = None;
        }
        match asset {
            Some(asset) => {
                if self.details.len() >= KEEP {
                    self.details.clear();
                }
                self.details.insert(id, asset);
            }
            None => {
                self.failed = Some((id, Instant::now()));
                self.backend.ctx.request_repaint_after(RETRY);
            }
        }
    }

    /// Nach einem Abgleich können sich Angaben geändert haben.
    pub fn refresh(&mut self) {
        self.details.clear();
    }

    fn request(&mut self, id: Uuid) {
        if self.job.as_ref().is_some_and(|(job, _)| *job == id)
            || self.failed.is_some_and(|(f, t)| f == id && t.elapsed() < RETRY)
        {
            return;
        }
        if let Some((_, job)) = self.job.take() {
            job.abort();
        }
        self.job = self.backend.load_detail(id).map(|job| (id, job));
    }

    /// `fixed`: nur ansehen, z. B. im Papierkorb.
    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx, photo: &Photo, fixed: bool) -> Option<Request> {
        let detail = self.details.get(&photo.id).cloned();
        if detail.is_none() {
            self.request(photo.id);
        }
        ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.add_space(8.0);
                ui.label(RichText::new("Informationen").size(18.0).strong());
                ui.add_space(8.0);
                let me = cx.data.me.as_ref().map(|m| m.id);
                let mine = !fixed && detail.as_ref().is_some_and(|d| me.is_some() && d.asset.owner_id == me);
                if editable(ui, "Aufgenommen", &[dates::full(photo.local_time)], mine, "Datum ändern") {
                    cx.open(DateWindow::new(vec![photo.clone()], detail.as_ref().map(|d| &d.asset)));
                }
                let Some(detail) = detail else {
                    ui.add_space(8.0);
                    ui.label(match self.failed {
                        Some((id, _)) if id == photo.id => "Angaben konnten nicht geladen werden.",
                        _ => "Lädt …",
                    });
                    return None;
                };
                let asset = &detail.asset;
                let empty = Exif::default();
                let exif = asset.exif_info.as_ref().unwrap_or(&empty);
                let text = exif.description.as_deref().unwrap_or_default();
                if mine {
                    self.description(ui, cx, photo.id, text);
                } else if !text.is_empty() {
                    section(ui, "Beschreibung", &[text.to_owned()]);
                }
                if mine && cx.data.prefs.ratings.enabled {
                    heading(ui, "Bewertung");
                    if let Some(rating) = stars(ui, exif.rating.filter(|r| *r > 0)) {
                        let call = Call::patch(format!("assets/{}", photo.id), json!({ "rating": rating }));
                        cx.call(call.then(|app, _| app.info.refresh()));
                    }
                }
                section(ui, "Datei", &file_lines(asset, exif));
                section(ui, "Kamera", &camera_lines(exif));
                let request = self.people(ui, cx.images, photo, &detail);
                tags(ui, cx, photo, asset, mine);
                albums(ui, cx, photo.id);
                self.place(ui, cx, photo, exif, mine);
                request
            })
            .inner
    }

    /// Wird beim Verlassen des Feldes gesichert.
    fn description(&mut self, ui: &mut Ui, cx: &mut Cx, id: Uuid, saved: &str) {
        heading(ui, "Beschreibung");
        if self.draft.as_ref().is_none_or(|d| d.0 != id) {
            self.draft = Some((id, saved.to_owned()));
        }
        let Some((_, text)) = &mut self.draft else { return };
        let field = TextEdit::multiline(text).id(Id::unique(("beschreibung", id))).desired_rows(1);
        let field = ui.add(field.hint_text("Beschreibung hinzufügen").desired_width(f32::INFINITY));
        if field.has_focus() {
            return;
        }
        if field.lost_focus() && text.trim() != saved {
            let change = json!({ "description": view::or_null(text) });
            cx.call(Call::patch(format!("assets/{id}"), change).then(|app, _| app.info.refresh()));
        } else if !field.lost_focus() && self.job.is_none() && text.as_str() != saved {
            // Von anderswo geändert.
            saved.clone_into(text);
        }
    }

    /// Gesichter auf dem Foto, auch solche ohne Person.
    fn people(
        &mut self,
        ui: &mut Ui,
        images: &mut Images,
        photo: &Photo,
        detail: &Detail,
    ) -> Option<Request> {
        self.highlight = None;
        let hidden = |f: &&Face| f.person.as_ref().is_some_and(|p| p.is_hidden);
        let faces: Vec<&Face> = detail.faces.iter().filter(|f| !hidden(f)).collect();
        if faces.is_empty() {
            return None;
        }
        heading(ui, "Personen");
        let mut request = None;
        ui.horizontal_wrapped(|ui| {
            for face in faces {
                let (rect, response) = ui.allocate_exact_size(vec2(FACE + 16.0, FACE + 24.0), Sense::click());
                let portrait = Rect::from_min_size(rect.min + vec2(8.0, 0.0), vec2(FACE, FACE));
                let text = match &face.person {
                    Some(person) => {
                        people::portrait(ui, images, person, portrait);
                        people::name_of(person).unwrap_or("Name?")
                    }
                    None => {
                        // Ausschnitt direkt aus dem Foto.
                        if let Some(t) = images.get(Key::new(photo, Kind::Preview)) {
                            let round = CornerRadius::same((FACE / 2.0) as u8);
                            let image = Image::new((t, portrait.size())).uv(crop(face)).corner_radius(round);
                            image.paint_at(ui, portrait);
                        }
                        "Wer ist das?"
                    }
                };
                let painter = ui.painter().with_clip_rect(rect);
                let pos = pos2(rect.center().x, portrait.bottom() + 4.0);
                let color = ui.visuals().text_color();
                painter.text(pos, Align2::CENTER_TOP, text, FontId::proportional(12.0), color);
                if response.hovered() {
                    self.highlight = Some(bounds(face));
                    let accent = ui.visuals().selection.bg_fill;
                    painter.circle_stroke(portrait.center(), FACE / 2.0 - 1.0, (2.0, accent));
                }
                let response = response.on_hover_cursor(CursorIcon::PointingHand);
                match &face.person {
                    None if response.clicked() => {
                        request = Some(Request::Dialog(Box::new(Dialog::face(face.id))))
                    }
                    None => {}
                    Some(person) => {
                        Popup::menu(&response).show(|ui| {
                            let named = people::name_of(person).is_some();
                            let rename = if named { "Person bearbeiten …" } else { "Name vergeben …" };
                            if ui.button(rename).clicked() {
                                request = Some(Request::Dialog(Box::new(Dialog::person(person))));
                            }
                            if ui.button("Das ist jemand anderes …").clicked() {
                                request = Some(Request::Dialog(Box::new(Dialog::face(face.id))));
                            }
                            if ui.button("Alle Fotos zeigen").clicked() {
                                request = Some(Request::OpenPerson(person.id));
                            }
                        });
                    }
                }
            }
        });
        request
    }

    fn place(&mut self, ui: &mut Ui, cx: &mut Cx, photo: &Photo, exif: &Exif, mine: bool) {
        let id = photo.id;
        let names: Vec<&str> = [&exif.city, &exif.state, &exif.country]
            .into_iter()
            .filter_map(|n| n.as_deref().filter(|n| !n.is_empty()))
            .collect();
        let (Some(lat), Some(lon)) = (exif.latitude, exif.longitude) else {
            let text = if names.is_empty() && mine { "Kein Ort".to_owned() } else { names.join(", ") };
            if editable(ui, "Ort", &[text], mine, "Ort ändern") {
                cx.open(PlaceWindow::new(vec![photo.clone()], None));
            }
            return;
        };
        if editable(ui, "Ort", &[names.join(", "), format!("{lat:.5}, {lon:.5}")], mine, "Ort ändern") {
            cx.open(PlaceWindow::new(vec![photo.clone()], Some((lat, lon))));
        }
        if self.map_for != Some(id) {
            self.map_for = Some(id);
            self.map = MapMemory::default();
            let _ = self.map.set_zoom(13.0);
        }
        let tiles = self.tiles.get_or_insert_with(|| places::osm_tiles(&self.backend.ctx));
        let here = lat_lon(lat, lon);
        ui.add_space(4.0);
        ui.allocate_ui(vec2(ui.available_width(), 220.0), |ui| {
            Map::new(Some(tiles), &mut self.map, here).panning(false).show(
                ui,
                |ui, response, projector, _| {
                    let p = projector.project(here).to_pos2();
                    ui.painter().circle(p, 8.0, Color32::from_rgb(220, 50, 50), (2.5, Color32::WHITE));
                    places::attribution(ui, response.rect);
                },
            );
        });
        ui.add_space(12.0);
    }
}

/// Was die App nach einem Klick in der Info-Leiste tun soll.
pub enum Request {
    Dialog(Box<Dialog>),
    OpenPerson(Uuid),
}

/// Gesicht als Anteil des Fotos (0–1).
fn bounds(face: &Face) -> Rect {
    let (w, h) = (face.image_width.max(1.0), face.image_height.max(1.0));
    Rect::from_min_max(
        pos2(face.bounding_box_x1 / w, face.bounding_box_y1 / h),
        pos2(face.bounding_box_x2 / w, face.bounding_box_y2 / h),
    )
}

/// Quadratischer Ausschnitt mit etwas Rand um das Gesicht.
fn crop(face: &Face) -> Rect {
    let (w, h) = (face.image_width.max(1.0), face.image_height.max(1.0));
    let b = bounds(face);
    let side = (b.width() * w).max(b.height() * h) * 1.3;
    Rect::from_center_size(b.center(), vec2(side / w, side / h))
        .intersect(Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))
}

/// Abschnitt mit Stift zum Ändern.
fn editable(ui: &mut Ui, title: &str, lines: &[String], mine: bool, hint: &str) -> bool {
    if !mine {
        section(ui, title, lines);
        return false;
    }
    ui.horizontal(|ui| {
        let space = ui.available_width() - 48.0;
        ui.vertical(|ui| {
            ui.set_width(space);
            section(ui, title, lines);
        });
        theme::icon_button(ui, icon::PENCIL, hint).clicked()
    })
    .inner
}

fn tags(ui: &mut Ui, cx: &mut Cx, photo: &Photo, asset: &Asset, mine: bool) {
    if asset.tags.is_empty() && !(mine && cx.data.prefs.tags.enabled) {
        return;
    }
    heading(ui, "Tags");
    ui.horizontal_wrapped(|ui| {
        for tag in &asset.tags {
            let text = RichText::new(format!("#{}", tag.value)).size(13.0);
            if ui.button(text).on_hover_text("Alle Fotos mit diesem Tag").clicked() {
                let (id, name) = (tag.id, tag.value.clone());
                cx.run(move |app| app.open_tag(id, name));
            }
            if mine && ui.small_button("✕").on_hover_text("Tag entfernen").clicked() {
                let body = json!({ "tagIds": [tag.id], "assetIds": [photo.id] });
                cx.call(Call::delete_with("tags/assets", body).then(|app, _| app.info.refresh()));
            }
        }
        if mine && ui.button("+ Tag").clicked() {
            cx.open(TagWindow::new(vec![photo.clone()]));
        }
    });
}

/// Alben, in denen das Foto liegt.
fn albums(ui: &mut Ui, cx: &mut Cx, id: Uuid) {
    let path = immich_api::with_query("albums", &[("assetId", &id.to_string())]);
    let Some(list) = cx.store.get(&path) else { return };
    let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
    if list.is_empty() {
        return;
    }
    heading(ui, "In Alben");
    for album in list {
        if ui.button(album.text("albumName")).clicked()
            && let Ok(id) = album.text("id").parse::<Uuid>()
        {
            cx.run(move |app| app.open_album(id));
        }
    }
}

fn heading(ui: &mut Ui, title: &str) {
    ui.add_space(12.0);
    ui.label(RichText::new(title).size(12.0).weak());
}

/// Überschrift mit Zeilen; leere Zeilen und leere Abschnitte fallen weg.
fn section(ui: &mut Ui, title: &str, lines: &[String]) {
    if lines.iter().all(String::is_empty) {
        return;
    }
    heading(ui, title);
    for line in lines.iter().filter(|l| !l.is_empty()) {
        ui.add(eframe::egui::Label::new(line).wrap());
    }
}

fn number(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    let text = if digits > 0 { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    text.replace('.', ",")
}

fn file_size(bytes: u64) -> String {
    match bytes as f64 {
        b if b >= 1e9 => format!("{} GB", number(b / 1e9, 2)),
        b if b >= 1e6 => format!("{} MB", number(b / 1e6, 1)),
        b => format!("{} KB", number(b / 1e3, 0)),
    }
}

fn file_lines(asset: &Asset, exif: &Exif) -> Vec<String> {
    let mut facts = Vec::new();
    let size = asset.width.zip(asset.height).or(exif.exif_image_width.zip(exif.exif_image_height));
    if let Some((w, h)) = size {
        facts.push(format!("{} MP", number(f64::from(w) * f64::from(h) / 1e6, 1)));
        facts.push(format!("{w} × {h}"));
    }
    if let Some(bytes) = exif.file_size_in_byte {
        facts.push(file_size(bytes));
    }
    vec![asset.original_file_name.clone(), facts.join("  ·  ")]
}

fn camera_lines(exif: &Exif) -> Vec<String> {
    let name = match (&exif.make, &exif.model) {
        // Viele Kameras wiederholen den Hersteller im Modellnamen.
        (Some(make), Some(model)) if !model.to_lowercase().starts_with(&make.to_lowercase()) => {
            format!("{make} {model}")
        }
        (_, Some(model)) => model.clone(),
        (Some(make), None) => make.clone(),
        (None, None) => String::new(),
    };
    let mut facts = Vec::new();
    if let Some(f) = exif.f_number {
        facts.push(format!("ƒ/{}", number(f, 1)));
    }
    if let Some(t) = exif.exposure_time.as_ref().filter(|t| !t.is_empty()) {
        facts.push(format!("{t} s"));
    }
    if let Some(mm) = exif.focal_length {
        facts.push(format!("{} mm", number(mm, 1)));
    }
    if let Some(iso) = exif.iso {
        facts.push(format!("ISO {iso}"));
    }
    vec![name, exif.lens_model.clone().unwrap_or_default(), facts.join("  ·  ")]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_numbers() {
        assert_eq!(file_size(3_450_000), "3,5 MB");
        assert_eq!(file_size(12_000), "12 KB");
        assert_eq!(number(8.0, 1), "8");
        assert_eq!(number(100.0, 0), "100");
    }

    #[test]
    fn camera_without_repeated_make() {
        let exif = Exif { make: Some("Canon".into()), model: Some("Canon EOS R6".into()), ..Exif::default() };
        assert_eq!(camera_lines(&exif)[0], "Canon EOS R6");
    }
}
