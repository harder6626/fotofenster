//! Fotos bearbeiten: Datum, Ort, Beschreibung, Tags und Stapel.

use std::collections::HashSet;

use eframe::egui::{self, Color32, Key as Kbd, RichText, ScrollArea, TextEdit, Ui, vec2};
use immich_api::types::Asset;
use immich_api::with_query;
use immich_cache::Photo;
use serde_json::{Value, json};
use uuid::Uuid;
use walkers::{HttpTiles, Map, MapMemory, lat_lon};

use crate::store::{Call, Json};
use crate::view::{self, Cx, View, buttons, field, title};
use crate::{dates, places, theme};

fn ids(photos: &[Photo]) -> Vec<Uuid> {
    photos.iter().map(|p| p.id).collect()
}

fn count(photos: &[Photo]) -> String {
    match photos.len() {
        1 => "1 Foto".into(),
        n => format!("{} Fotos", crate::thousands(n as u32)),
    }
}

/// Ändert Angaben mehrerer Fotos auf einmal.
pub fn patch(photos: &[Photo], mut change: Value) -> Call {
    change["ids"] = json!(ids(photos));
    Call::patch("assets", change).then(|app, _| app.photos_changed())
}

/// Datum und Uhrzeit setzen oder verschieben.
pub struct DateWindow {
    photos: Vec<Photo>,
    date: String,
    time: String,
    zone: String,
    shift: bool,
    /// Tage, Stunden, Minuten
    by: [i64; 3],
}

impl DateWindow {
    /// `asset` liefert bei einem einzelnen Foto die Zeitzone.
    pub fn new(photos: Vec<Photo>, asset: Option<&Asset>) -> Self {
        let at = photos.first().map_or(0, |p| p.local_time);
        let zone = match asset.and_then(|a| dates::parse(&a.file_created_at)) {
            Some(utc) => at - utc,
            None => dates::local_offset(at),
        };
        let (date, time) = dates::to_fields(at);
        let zone = dates::iso_local(0, zone / 60).split_off(23);
        Self { photos, date, time, zone, shift: false, by: [0; 3] }
    }

    fn change(&self) -> Option<Value> {
        if self.shift {
            let minutes = self.by[0] * 1440 + self.by[1] * 60 + self.by[2];
            return (minutes != 0).then(|| json!({ "dateTimeRelative": minutes }));
        }
        let at = dates::from_fields(&self.date, &self.time)?;
        Some(json!({ "dateTimeOriginal": dates::iso_local(at, dates::offset(&self.zone)?) }))
    }
}

impl View for DateWindow {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, "Datum ändern");
        if self.photos.len() > 1 {
            ui.label(format!("Gilt für {}.", count(&self.photos)));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.shift, false, "Festes Datum");
                ui.selectable_value(&mut self.shift, true, "Verschieben");
            });
            ui.add_space(6.0);
        }
        if self.shift {
            ui.horizontal(|ui| {
                for (value, text) in self.by.iter_mut().zip(["Tage", "Stunden", "Minuten"]) {
                    ui.add(egui::DragValue::new(value).range(-40_000..=40_000));
                    ui.label(text);
                }
            });
            view::muted(ui, "Minus bedeutet früher, Plus später.");
        } else {
            field(ui, "Datum (TT.MM.JJJJ)", &mut self.date);
            field(ui, "Uhrzeit", &mut self.time);
            field(ui, "Zeitzone (Abstand zu UTC)", &mut self.zone);
            if self.change().is_none() {
                ui.colored_label(theme::of(ui).danger, "Bitte so schreiben: 31.12.2001, 14:05 und +01:00");
            }
        }
        let change = self.change();
        if buttons(ui, cx, "Sichern", change.is_some())
            && let Some(change) = change
        {
            cx.submit(patch(&self.photos, change).say("Datum geändert."));
        }
    }
}

/// Karte mit Suche, auf der man einen Ort anklickt.
pub struct PlacePicker {
    pub point: Option<(f64, f64)>,
    tiles: Option<HttpTiles>,
    map: MapMemory,
    start: (f64, f64),
    search: String,
    /// Wonach gerade gesucht wird.
    asked: String,
}

impl PlacePicker {
    pub fn new(point: Option<(f64, f64)>) -> Self {
        let mut map = MapMemory::default();
        let _ = map.set_zoom(if point.is_some() { 12.0 } else { 4.5 });
        let start = point.unwrap_or((51.0, 10.0));
        Self { point, tiles: None, map, start, search: String::new(), asked: String::new() }
    }

    pub fn set(&mut self, lat: f64, lon: f64) {
        self.point = Some((lat, lon));
        self.map.center_at(lat_lon(lat, lon));
        if self.map.zoom() < 10.0 {
            let _ = self.map.set_zoom(12.0);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx, height: f32) {
        ui.horizontal(|ui| {
            let width = ui.available_width() - 90.0;
            let edit = TextEdit::singleline(&mut self.search).hint_text("Ort oder 52.5, 13.4");
            let response = ui.add(edit.desired_width(width));
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Kbd::Enter));
            if ui.button("Suchen").clicked() || enter {
                match coordinates(&self.search) {
                    Some((lat, lon)) => self.set(lat, lon),
                    None => self.asked = self.search.trim().to_owned(),
                }
            }
        });
        if !self.asked.is_empty() {
            let path = with_query("search/places", &[("name", &self.asked)]);
            match cx.store.get(&path) {
                Some(found) => {
                    let list = found.as_array().map(Vec::as_slice).unwrap_or_default();
                    if list.is_empty() {
                        view::muted(ui, "Kein Ort gefunden.");
                    }
                    ScrollArea::vertical().id_salt("orte").max_height(96.0).show(ui, |ui| {
                        for place in list.iter().take(20) {
                            let region: Vec<&str> = [place.text("admin2name"), place.text("admin1name")]
                                .into_iter()
                                .filter(|t| !t.is_empty())
                                .collect();
                            let text = format!("{}  {}", place.text("name"), region.join(", "));
                            if ui.selectable_label(false, text).clicked()
                                && let (Some(lat), Some(lon)) =
                                    (place["latitude"].as_f64(), place["longitude"].as_f64())
                            {
                                self.set(lat, lon);
                                self.asked.clear();
                            }
                        }
                    });
                }
                None => view::muted(ui, cx.store.error(&path).unwrap_or("Sucht …")),
            }
        }
        ui.add_space(6.0);
        let tiles = self.tiles.get_or_insert_with(|| places::osm_tiles(ui.ctx()));
        let (point, start) = (&mut self.point, lat_lon(self.start.0, self.start.1));
        ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
            Map::new(Some(tiles), &mut self.map, start).double_click_to_zoom(false).show(
                ui,
                |ui, response, projector, _| {
                    if response.clicked()
                        && let Some(at) = response.interact_pointer_pos()
                    {
                        let at = projector.unproject(at.to_vec2());
                        *point = Some((at.y(), at.x()));
                    }
                    if let Some((lat, lon)) = *point {
                        let p = projector.project(lat_lon(lat, lon)).to_pos2();
                        if response.rect.contains(p) {
                            ui.painter().circle(
                                p,
                                8.0,
                                Color32::from_rgb(220, 50, 50),
                                (2.5, Color32::WHITE),
                            );
                        }
                    }
                    places::attribution(ui, response.rect);
                },
            );
        });
        match self.point {
            Some((lat, lon)) => view::muted(ui, format!("{lat:.5}, {lon:.5}")),
            None => view::muted(ui, "Klicke auf die Karte, um einen Ort zu setzen."),
        }
    }
}

/// `52.5, 13.4` oder `52,5; 13,4`
fn coordinates(text: &str) -> Option<(f64, f64)> {
    let (lat, lon) =
        text.split_once(';').or_else(|| text.split_once(", ")).or_else(|| text.split_once(','))?;
    let number = |t: &str| t.trim().replace(',', ".").parse::<f64>().ok();
    let (lat, lon) = (number(lat)?, number(lon)?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

pub struct PlaceWindow {
    photos: Vec<Photo>,
    picker: PlacePicker,
}

impl PlaceWindow {
    pub fn new(photos: Vec<Photo>, at: Option<(f64, f64)>) -> Self {
        Self { photos, picker: PlacePicker::new(at) }
    }
}

impl View for PlaceWindow {
    fn width(&self) -> f32 {
        620.0
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, "Ort ändern");
        if self.photos.len() > 1 {
            ui.label(format!("Gilt für {}.", count(&self.photos)));
        }
        self.picker.show(ui, cx, 340.0);
        if buttons(ui, cx, "Sichern", self.picker.point.is_some())
            && let Some((lat, lon)) = self.picker.point
        {
            let change = json!({ "latitude": lat, "longitude": lon });
            cx.submit(patch(&self.photos, change).say("Ort geändert.").refresh("map"));
        }
    }
}

pub struct TextWindow {
    photos: Vec<Photo>,
    text: String,
}

impl TextWindow {
    pub fn new(photos: Vec<Photo>) -> Self {
        Self { photos, text: String::new() }
    }
}

impl View for TextWindow {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, "Beschreibung ändern");
        ui.label(format!("Ersetzt die Beschreibung von {}.", count(&self.photos)));
        ui.add(TextEdit::multiline(&mut self.text).desired_rows(3).desired_width(f32::INFINITY));
        if buttons(ui, cx, "Sichern", true) {
            let text = self.text.trim();
            let change = json!({ "description": if text.is_empty() { Value::Null } else { text.into() } });
            cx.submit(patch(&self.photos, change).say("Beschreibung geändert."));
        }
    }
}

/// Tags an Fotos hängen, vorhandene oder neue.
pub struct TagWindow {
    photos: Vec<Photo>,
    search: String,
    chosen: HashSet<String>,
}

impl TagWindow {
    pub fn new(photos: Vec<Photo>) -> Self {
        Self { photos, search: String::new(), chosen: HashSet::new() }
    }
}

impl View for TagWindow {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, "Tags hinzufügen");
        let edit =
            TextEdit::singleline(&mut self.search).hint_text("Suchen oder neuer Tag, z. B. Reisen/Italien");
        let response = ui.add(edit.desired_width(f32::INFINITY));
        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Kbd::Enter));
        let typed = self.search.trim().trim_matches('/').to_owned();
        let tags = cx.store.get("tags");
        let all: Vec<&str> = tags
            .as_deref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|t| t.text("value"))
            .collect();
        let known = all.iter().any(|t| t.to_lowercase() == typed.to_lowercase());
        if !typed.is_empty() && !known && (ui.button(format!("Neuer Tag „{typed}“")).clicked() || enter) {
            self.chosen.insert(typed.clone());
            self.search.clear();
        }
        ui.add_space(6.0);
        ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
            let fresh =
                self.chosen.iter().filter(|c| !all.contains(&c.as_str())).cloned().collect::<Vec<_>>();
            for name in fresh.iter().map(String::as_str).chain(all.iter().copied()) {
                if !name.to_lowercase().contains(&typed.to_lowercase()) {
                    continue;
                }
                let mut on = self.chosen.contains(name);
                if ui.checkbox(&mut on, name).changed() {
                    if on {
                        self.chosen.insert(name.to_owned());
                    } else {
                        self.chosen.remove(name);
                    }
                }
            }
        });
        if buttons(ui, cx, "Hinzufügen", !self.chosen.is_empty()) {
            let assets = ids(&self.photos);
            // Legt fehlende Tags an und nennt zu allen die Nummer.
            let names: Vec<&String> = self.chosen.iter().collect();
            let call = Call::put("tags", json!({ "tags": names })).refresh("tags").then(move |app, tags| {
                let tags: Vec<&str> = tags.as_array().into_iter().flatten().map(|t| t.text("id")).collect();
                let body = json!({ "tagIds": tags, "assetIds": assets });
                let call = Call::put("tags/assets", body).say("Tags hinzugefügt.");
                app.store.call(call.then(|app, _| app.photos_changed()));
            });
            cx.submit(call);
        }
    }
}

/// Mehrere Fotos zu einem Stapel zusammenlegen; das erste liegt oben.
pub fn stack(photos: &[Photo]) -> Call {
    let text = format!("{} gestapelt.", count(photos));
    Call::post("stacks", json!({ "assetIds": ids(photos) }))
        .what("Stapeln")
        .say(text)
        .refresh("stacks")
        .then(|app, _| app.photos_changed())
}

pub fn unstack(stack: Uuid) -> Call {
    Call::delete(format!("stacks/{stack}"))
        .what("Stapel")
        .say("Stapel aufgelöst.")
        .refresh("stacks")
        .then(|app, _| app.photos_changed())
}

/// Sterne zum Anklicken; noch einmal auf denselben entfernt die Bewertung.
pub fn stars(ui: &mut Ui, rating: Option<u8>) -> Option<Option<u8>> {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let c = theme::of(ui);
        for n in 1..=5u8 {
            let on = rating.is_some_and(|r| r >= n);
            let sign = if on { theme::icon::STAR_ON } else { theme::icon::STAR };
            let color = if on { c.primary } else { c.muted };
            if theme::icon_button_colored(ui, sign, &format!("{n} Sterne"), color).clicked() {
                out = Some((rating != Some(n)).then_some(n));
            }
        }
        if rating.is_some() && ui.button(RichText::new("Entfernen").size(12.0)).clicked() {
            out = Some(None);
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_coordinates() {
        assert_eq!(coordinates("52.5, 13.4"), Some((52.5, 13.4)));
        assert_eq!(coordinates("52,5; 13,4"), Some((52.5, 13.4)));
        assert_eq!(coordinates("-33.9,151.2"), Some((-33.9, 151.2)));
        assert_eq!(coordinates("Berlin, Mitte"), None);
        assert_eq!(coordinates("95, 10"), None);
    }

    #[test]
    fn shifting_needs_an_amount() {
        let mut w = DateWindow::new(Vec::new(), None);
        w.shift = true;
        assert!(w.change().is_none());
        w.by = [-1, 2, 5];
        assert_eq!(w.change().unwrap()["dateTimeRelative"], -1440 + 125);
    }
}
