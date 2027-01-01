//! Werkzeuge: Duplikate prüfen und Standorte verwalten.

use std::collections::{HashMap, HashSet};

use eframe::egui::{
    self, Align, Color32, Frame, Key as Kbd, Layout, Panel, RichText, ScrollArea, TextEdit, Ui, vec2,
};
use immich_cache::Photo;
use serde_json::{Value, json};

use crate::edit::{PlacePicker, patch};
use crate::store::{Call, Json, photos};
use crate::theme::{self, icon};
use crate::view::{self, Cx, View};
use crate::{dates, pages};

/// Meldung, wenn der Server einen Teil einer Sammel-Aktion abgelehnt hat.
fn refused(answer: &Value) -> usize {
    answer.as_array().into_iter().flatten().filter(|r| r["success"] == false).count()
}

#[derive(Default)]
pub struct Duplicates {
    at: usize,
    /// Gruppe → Fotos, die bleiben.
    keep: HashMap<String, HashSet<String>>,
}

impl Duplicates {
    fn keep<'a>(&'a mut self, group: &Value) -> &'a mut HashSet<String> {
        self.keep.entry(group.text("duplicateId").to_owned()).or_insert_with(|| best(group))
    }

    fn resolve(&mut self, groups: &[Value], suggested: bool) -> Call {
        let mut trashed = 0;
        let groups: Vec<Value> = groups
            .iter()
            .map(|g| {
                let keep = if suggested { best(g) } else { self.keep(g).clone() };
                let (keep, trash): (Vec<&str>, Vec<&str>) =
                    g.list("assets").iter().map(|a| a.text("id")).partition(|id| keep.contains(*id));
                trashed += trash.len();
                json!({ "duplicateId": g["duplicateId"], "keepAssetIds": keep, "trashAssetIds": trash })
            })
            .collect();
        Call::post("duplicates/resolve", json!({ "groups": groups }))
            .what("Duplikate")
            .refresh("duplicates")
            .then(move |app, answer| {
                match refused(answer) {
                    0 if trashed == 1 => app.say("1 Duplikat entfernt."),
                    0 => app.say(format!("{trashed} Duplikate entfernt.")),
                    n => app.say(format!("{n} Gruppen hat der Server abgelehnt.")),
                }
                app.photos_changed();
            })
    }

    /// Ohne Papierkorb wird sofort gelöscht, dann immer nachfragen.
    fn send(&mut self, cx: &mut Cx, groups: &[Value], suggested: bool) {
        // Noch nicht bekannt zählt als ausgeschaltet: lieber einmal zu viel fragen.
        let trash = cx.store.get("server/features").is_some_and(|f| f.flag("trash"));
        let call = self.resolve(groups, suggested);
        if trash && !suggested {
            return cx.call(call);
        }
        let text = match (trash, suggested) {
            (true, _) => "In jeder Gruppe bleibt das beste Foto. Alle anderen kommen in den Papierkorb.",
            (false, true) => {
                "In jeder Gruppe bleibt das beste Foto. Alle anderen werden ENDGÜLTIG gelöscht, \
                 denn der Papierkorb ist auf dem Server ausgeschaltet."
            }
            (false, false) => {
                "Der Papierkorb ist auf dem Server ausgeschaltet: Die Fotos werden ENDGÜLTIG gelöscht."
            }
        };
        cx.confirm("Duplikate entfernen?", text, "Entfernen", call);
    }
}

/// Vorschlag des Servers. Ohne Vorschlag bleibt alles, sonst wäre die ganze Gruppe weg.
fn best(group: &Value) -> HashSet<String> {
    let all: HashSet<String> = group.list("assets").iter().map(|a| a.text("id").to_owned()).collect();
    let best = group.list("suggestedKeepAssetIds").iter().filter_map(Value::as_str);
    let best: HashSet<String> = best.filter(|id| all.contains(*id)).map(str::to_owned).collect();
    if best.is_empty() { all } else { best }
}

fn groups(cx: &mut Cx) -> Option<Vec<Value>> {
    let list = cx.store.get("duplicates")?;
    Some(list.as_array()?.iter().filter(|g| g.list("assets").len() > 1).cloned().collect())
}

impl View for Duplicates {
    fn actions(&mut self, ui: &mut Ui, cx: &mut Cx) {
        // Schon laden, damit beim Klick klar ist, ob es einen Papierkorb gibt.
        cx.store.get("server/features");
        let Some(groups) = groups(cx).filter(|g| !g.is_empty()) else { return };
        if theme::text_button(ui, icon::DELETE, "Alle Duplikate entfernen").clicked() {
            self.send(cx, &groups, true);
        }
        if theme::text_button(ui, icon::CHECK, "Alle behalten").clicked() {
            let ids: Vec<&Value> = groups.iter().map(|g| &g["duplicateId"]).collect();
            let call = Call::delete_with("duplicates", json!({ "ids": ids })).refresh("duplicates");
            let text = "Alle Fotos bleiben, und diese Gruppen werden nicht mehr als Duplikate angezeigt.";
            cx.confirm("Alle behalten?", text, "Alle behalten", call);
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some(groups) = groups(cx) else { return view::waiting(ui, cx, "duplicates") };
        if groups.is_empty() {
            return pages::hint(ui, "Keine Duplikate gefunden.");
        }
        self.at = self.at.min(groups.len() - 1);
        let (mut back, mut next) = (false, false);
        ui.horizontal(|ui| {
            back = theme::icon_button(ui, icon::LEFT, "Vorherige Gruppe (←)").clicked();
            ui.label(format!("Gruppe {} von {}", self.at + 1, groups.len()));
            next = theme::icon_button(ui, icon::RIGHT, "Nächste Gruppe (→)").clicked();
            ui.add_space(12.0);
            view::muted(ui, "Klicke auf die Fotos, die bleiben sollen.");
        });
        if ui.memory(|m| m.focused().is_none()) {
            ui.input(|i| {
                back |= i.key_pressed(Kbd::ArrowLeft);
                next |= i.key_pressed(Kbd::ArrowRight);
            });
        }
        let group = &groups[self.at];
        if back {
            self.at = self.at.saturating_sub(1);
        } else if next {
            self.at += 1;
        }
        let assets = group.list("assets");
        let list = photos(assets);
        let keep = self.keep(group);
        let (kept, total) = (keep.len(), assets.len());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let text = match total - kept {
                0 => "Alle behalten".to_owned(),
                n if n == total => "Alle entfernen".to_owned(),
                n => format!("{kept} behalten, {n} entfernen"),
            };
            if theme::primary_button(ui, &text).clicked() {
                self.send(cx, std::slice::from_ref(group), false);
            }
            if ui.button("Stapeln").on_hover_text("Alle behalten und zu einem Stapel zusammenlegen").clicked()
            {
                let ids: Vec<&str> = assets.iter().map(|a| a.text("id")).collect();
                let done = json!({ "ids": ids, "duplicateId": null });
                let call =
                    Call::post("stacks", json!({ "assetIds": ids })).what("Stapeln").then(move |app, _| {
                        let call = Call::patch("assets", done).say("Gestapelt.").refresh("duplicates");
                        app.store.call(call.then(|app, _| app.photos_changed()));
                    });
                cx.call(call);
            }
            if ui.button("Groß ansehen").clicked() {
                let list = list.clone();
                cx.run(move |app| app.open_photos("Duplikate".into(), list, Some(0)));
            }
        });
        ui.add_space(10.0);
        let keep = self.keep(group);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (asset, photo) in assets.iter().zip(&list) {
                    let id = asset.text("id");
                    let on = keep.contains(id);
                    let c = theme::of(ui);
                    let color = if on { c.ok } else { c.danger };
                    let frame = Frame::new().stroke((2.0, color)).corner_radius(14).inner_margin(10);
                    let clicked = frame
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(260.0);
                                let clicked =
                                    view::picture(ui, cx.images, photo, vec2(260.0, 260.0)).clicked();
                                let text = if on { "Behalten" } else { "Entfernen" };
                                ui.label(RichText::new(text).font(theme::medium(14.0)).color(color));
                                facts(ui, asset, photo);
                                clicked
                            })
                            .inner
                        })
                        .inner;
                    if clicked && !keep.remove(id) {
                        keep.insert(id.to_owned());
                    }
                }
            });
        });
    }
}

fn facts(ui: &mut Ui, asset: &Value, photo: &Photo) {
    ui.add(egui::Label::new(asset.text("originalFileName")).truncate());
    let exif = &asset["exifInfo"];
    let mut line = vec![theme::bytes(exif.number("fileSizeInByte"))];
    if let (Some(w), Some(h)) = (asset["width"].as_u64(), asset["height"].as_u64()) {
        line.push(format!("{w} × {h}"));
    }
    view::muted(ui, line.join(" · "));
    view::muted(ui, dates::full(photo.local_time));
    let place = [exif.text("city"), exif.text("country")];
    let place: Vec<&str> = place.into_iter().filter(|t| !t.is_empty()).collect();
    view::muted(ui, if place.is_empty() { "Kein Ort".into() } else { place.join(", ") });
}

const PER_PAGE: u32 = 250;

/// Fehlende oder falsche Aufnahmeorte für viele Fotos nachtragen.
pub struct Geo {
    from: String,
    to: String,
    only_missing: bool,
    page: u32,
    chosen: HashMap<String, Photo>,
    picker: PlacePicker,
}

impl Default for Geo {
    fn default() -> Self {
        let now = dates::now();
        Self {
            from: dates::to_fields(now - 90 * 86_400).0,
            to: dates::to_fields(now).0,
            only_missing: false,
            page: 1,
            chosen: HashMap::new(),
            picker: PlacePicker::new(None),
        }
    }
}

impl Geo {
    /// Suchanfrage; `None`, wenn ein Datum nicht lesbar ist.
    fn query(&self) -> Option<Value> {
        let (from, to) = (dates::from_fields(&self.from, "0:00")?, dates::from_fields(&self.to, "23:59:59")?);
        Some(json!({
            "takenAfter": dates::iso_utc(from - dates::local_offset(from)),
            "takenBefore": dates::iso_utc(to - dates::local_offset(to)),
            "withExif": true, "page": self.page, "size": PER_PAGE,
        }))
    }
}

impl View for Geo {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let side = Panel::right("ort-wahl").frame(Frame::new().inner_margin(12)).resizable(false);
        side.exact_size(380.0).show(ui, |ui| {
            ui.label(RichText::new("Neuer Ort").font(theme::medium(16.0)));
            self.picker.show(ui, cx, 300.0);
            ui.add_space(10.0);
            let n = self.chosen.len();
            let text = if n == 1 { "Auf 1 Foto anwenden".into() } else { format!("Auf {n} Fotos anwenden") };
            let ready = n > 0 && self.picker.point.is_some();
            let clicked = ui.add_enabled_ui(ready, |ui| theme::primary_button(ui, &text).clicked()).inner;
            if clicked && let Some((lat, lon)) = self.picker.point {
                let list: Vec<Photo> = self.chosen.values().cloned().collect();
                let call = patch(&list, json!({ "latitude": lat, "longitude": lon }))
                    .say("Ort geändert.")
                    .refresh("post:search/metadata");
                let text = format!("Bei {n} ausgewählten Fotos wird der Ort ersetzt.");
                cx.confirm("Ort ändern?", text, "Ort ändern", call);
                self.chosen.clear();
            }
            view::muted(ui, "Tipp: Mit dem Stecknadel-Knopf übernimmst du den Ort eines anderen Fotos.");
        });
        ui.horizontal(|ui| {
            let mut changed = false;
            ui.label("Von");
            changed |= ui.add(TextEdit::singleline(&mut self.from).desired_width(112.0)).changed();
            ui.label("bis");
            changed |= ui.add(TextEdit::singleline(&mut self.to).desired_width(112.0)).changed();
            ui.checkbox(&mut self.only_missing, "Nur ohne Ort");
            if changed {
                self.page = 1;
            }
            if !self.chosen.is_empty() && ui.button("Auswahl aufheben").clicked() {
                self.chosen.clear();
            }
        });
        ui.add_space(8.0);
        let Some(query) = self.query() else {
            return pages::hint(ui, "Bitte das Datum so schreiben: 31.12.2001");
        };
        let Some(found) = cx.store.post("search/metadata", &query) else {
            return view::waiting(ui, cx, &format!("post:search/metadata {query}"));
        };
        let more = found["assets"]["nextPage"].is_string();
        let assets: Vec<&Value> = found["assets"]
            .list("items")
            .iter()
            .filter(|a| !self.only_missing || a["exifInfo"]["latitude"].is_null())
            .collect();
        ui.horizontal(|ui| {
            if self.page > 1 && ui.button("Vorige Seite").clicked() {
                self.page -= 1;
            }
            if more && ui.button("Nächste Seite").clicked() {
                self.page += 1;
            }
            if !assets.is_empty() && ui.button("Alle auf dieser Seite auswählen").clicked() {
                for a in &assets {
                    for p in photos(std::slice::from_ref(*a)) {
                        self.chosen.insert(p.id.to_string(), p);
                    }
                }
            }
        });
        if assets.is_empty() {
            return pages::hint(ui, "Keine Fotos in diesem Zeitraum.");
        }
        const TILE: f32 = 132.0;
        let columns = ((ui.available_width() / (TILE + 6.0)) as usize).max(1);
        let rows = assets.len().div_ceil(columns);
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, TILE + 22.0, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for asset in assets.iter().skip(row * columns).take(columns) {
                        let Some(photo) = photos(std::slice::from_ref(*asset)).pop() else { continue };
                        self.tile(ui, cx, asset, photo, TILE);
                    }
                });
            }
        });
    }
}

impl Geo {
    fn tile(&mut self, ui: &mut Ui, cx: &mut Cx, asset: &Value, photo: Photo, size: f32) {
        let c = theme::of(ui);
        let id = photo.id.to_string();
        let on = self.chosen.contains_key(&id);
        ui.vertical(|ui| {
            ui.set_width(size);
            let response = view::picture(ui, cx.images, &photo, vec2(size, size));
            let rect = response.rect;
            if on {
                ui.painter().rect_stroke(rect, 8.0, (4.0, c.primary), egui::StrokeKind::Inside);
                theme::paint_icon(
                    ui.painter(),
                    rect.left_top() + vec2(18.0, 18.0),
                    icon::CHECK_CIRCLE,
                    24.0,
                    c.primary,
                );
            }
            let exif = &asset["exifInfo"];
            let at = exif["latitude"].as_f64().zip(exif["longitude"].as_f64());
            if let Some((lat, lon)) = at {
                let pin =
                    egui::Rect::from_center_size(rect.right_bottom() - vec2(18.0, 18.0), vec2(30.0, 30.0));
                let button = ui
                    .interact(pin, egui::Id::unique(("ort-von", photo.id)), egui::Sense::click())
                    .on_hover_text("Diesen Ort übernehmen");
                ui.painter().circle_filled(pin.center(), 15.0, Color32::from_black_alpha(150));
                theme::paint_icon(ui.painter(), pin.center(), icon::PLACE, 19.0, Color32::WHITE);
                if button.clicked() {
                    self.picker.set(lat, lon);
                }
            }
            let name = match (exif.text("city"), at) {
                ("", None) => "Kein Ort",
                ("", Some(_)) => "Ohne Namen",
                (city, _) => city,
            };
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                ui.add(egui::Label::new(RichText::new(name).size(12.0).color(c.muted)).truncate());
            });
            if response.clicked() {
                if on {
                    self.chosen.remove(&id);
                } else {
                    self.chosen.insert(id, photo);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestion_is_kept_and_the_rest_goes() {
        let group = json!({
            "duplicateId": "g", "suggestedKeepAssetIds": ["a"],
            "assets": [{ "id": "a" }, { "id": "b" }, { "id": "c" }],
        });
        let mut d = Duplicates::default();
        assert_eq!(d.keep(&group).len(), 1);
        d.keep(&group).insert("b".into());
        assert_eq!(d.keep(&group).len(), 2);
        let unsure = json!({ "duplicateId": "h", "assets": [{ "id": "a" }, { "id": "b" }] });
        assert_eq!(best(&unsure).len(), 2);
        assert_eq!(refused(&json!([{ "success": true }, { "success": false }])), 1);
    }
}
