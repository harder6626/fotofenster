//! Tags, Ordner und Erinnerungen.

use std::collections::HashSet;

use eframe::egui::{
    self, Align2, Color32, CursorIcon, Rect, RichText, ScrollArea, Sense, Ui, UiBuilder, pos2, vec2,
};
use immich_api::types::Tag;
use immich_api::with_query;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::images::{Images, Kind};
use crate::store::{Call, Json, Store, photos};
use crate::theme::{self, icon};
use crate::view::{self, Cx, View, buttons, field, title};
use crate::{dates, pages};

pub fn color(text: &str) -> Option<Color32> {
    Color32::from_hex(text).ok()
}

#[derive(Default)]
pub struct Tags {
    closed: HashSet<Uuid>,
}

impl View for Tags {
    fn actions(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if theme::text_button(ui, icon::PLUS, "Tag erstellen").clicked() {
            cx.open(TagEdit::new(None, String::new()));
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some(list) = cx.store.get("tags") else { return view::waiting(ui, cx, "tags") };
        let mut tags: Vec<Tag> = serde_json::from_value((*list).clone()).unwrap_or_default();
        if tags.is_empty() {
            return pages::hint(ui, "Mit Tags ordnest du Fotos nach Themen. Lege oben rechts den ersten an.");
        }
        // Nach ganzem Namen sortiert stehen Unterbegriffe direkt unter ihrem Oberbegriff.
        tags.sort_by_key(|t| t.value.to_lowercase().replace('/', "\u{1}"));
        let parents: HashSet<Uuid> = tags.iter().filter_map(|t| t.parent_id).collect();
        pages::centered(ui, 720.0, |ui| {
            let mut hidden: Vec<Uuid> = Vec::new();
            for tag in &tags {
                if tag.parent_id.is_some_and(|p| hidden.contains(&p) || self.closed.contains(&p)) {
                    hidden.push(tag.id);
                    continue;
                }
                let depth = tag.value.matches('/').count() as f32;
                ui.horizontal(|ui| {
                    ui.add_space(depth * 24.0);
                    if parents.contains(&tag.id) {
                        let open = !self.closed.contains(&tag.id);
                        let sign = if open { icon::DOWN } else { icon::RIGHT };
                        if theme::icon_button(ui, sign, "Auf- und zuklappen").clicked()
                            && !self.closed.remove(&tag.id)
                        {
                            self.closed.insert(tag.id);
                        }
                    } else {
                        ui.add_space(48.0);
                    }
                    let tint = tag.color.as_deref().and_then(color).unwrap_or(theme::of(ui).primary);
                    if theme::button(ui, Some(icon::TAG), &tag.name, tint, None).clicked() {
                        let (id, name) = (tag.id, tag.value.clone());
                        cx.run(move |app| app.open_tag(id, name));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::icon_button(ui, icon::DELETE, "Tag löschen").clicked() {
                            let call = Call::delete(format!("tags/{}", tag.id)).refresh("tags");
                            let call = call.say("Tag gelöscht.").then(|app, _| app.photos_changed());
                            let text = "Der Tag und seine Unterbegriffe verschwinden. Die Fotos bleiben.";
                            cx.confirm(format!("Tag „{}“ löschen?", tag.value), text, "Tag löschen", call);
                        }
                        if theme::icon_button(ui, icon::PENCIL, "Tag bearbeiten").clicked() {
                            cx.open(TagEdit::new(Some(tag.clone()), String::new()));
                        }
                        if theme::icon_button(ui, icon::PLUS, "Unterbegriff anlegen").clicked() {
                            cx.open(TagEdit::new(None, format!("{}/", tag.value)));
                        }
                    });
                });
            }
        });
    }
}

struct TagEdit {
    tag: Option<Tag>,
    name: String,
    color: Option<Color32>,
}

impl TagEdit {
    fn new(tag: Option<Tag>, start: String) -> Self {
        let name = tag.as_ref().map_or(start, |t| t.name.clone());
        let color = tag.as_ref().and_then(|t| color(t.color.as_deref()?));
        Self { tag, name, color }
    }
}

impl View for TagEdit {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, if self.tag.is_some() { "Tag bearbeiten" } else { "Tag erstellen" });
        field(ui, "Name", &mut self.name);
        if self.tag.is_none() {
            view::muted(ui, "Mit / legst du Unterbegriffe an, z. B. Reisen/Italien.");
        } else {
            ui.horizontal(|ui| {
                ui.label("Farbe");
                let mut color = self.color.unwrap_or(theme::of(ui).primary);
                if ui.color_edit_button_srgba(&mut color).changed() {
                    self.color = Some(color);
                }
                if self.color.is_some() && ui.button("Ohne Farbe").clicked() {
                    self.color = None;
                }
            });
        }
        let name = self.name.trim().trim_matches('/').to_owned();
        let ready = !name.is_empty() && (self.tag.is_none() || !name.contains('/'));
        if buttons(ui, cx, "Sichern", ready) {
            let call = match &self.tag {
                None => Call::put("tags", json!({ "tags": [name] })),
                Some(tag) => {
                    let color = self.color.map(|c| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()));
                    Call::patch(format!("tags/{}", tag.id), json!({ "name": name, "color": color }))
                }
            };
            cx.submit(call.refresh("tags").say("Tag gesichert.").then(|app, _| app.info.refresh()));
        }
    }
}

/// Ordner, in denen die Dateien auf dem Server liegen.
#[derive(Default)]
pub struct Folders {
    path: String,
}

impl Folders {
    /// Direkte Unterordner von `path`, auch wenn dazwischen keine Fotos liegen.
    fn children<'a>(&self, all: &[&'a str]) -> Vec<&'a str> {
        let start = if self.path.is_empty() { String::new() } else { format!("{}/", self.path) };
        let mut list: Vec<&str> = all
            .iter()
            .filter_map(|p| p.trim_matches('/').strip_prefix(start.as_str()))
            .filter_map(|rest| rest.split('/').next())
            .filter(|name| !name.is_empty())
            .collect();
        list.sort_unstable_by_key(|n| n.to_lowercase());
        list.dedup();
        list
    }
}

impl View for Folders {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        const PATHS: &str = "view/folder/unique-paths";
        let Some(list) = cx.store.get(PATHS) else { return view::waiting(ui, cx, PATHS) };
        let all: Vec<&str> = list.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        // Der Server nennt Pfade mal mit, mal ohne Schrägstrich am Anfang: genau so zurückschicken.
        let exact = all.iter().find(|p| p.trim_matches('/') == self.path).copied();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Alle Ordner").clicked() {
                self.path.clear();
            }
            let parts: Vec<String> =
                self.path.split('/').filter(|p| !p.is_empty()).map(str::to_owned).collect();
            for (n, part) in parts.iter().enumerate() {
                ui.label("›");
                if ui.button(part).clicked() {
                    self.path = parts[..=n].join("/");
                }
            }
        });
        ui.add_space(8.0);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let children = self.children(&all);
            if all.is_empty() {
                pages::hint(ui, "Keine Ordner gefunden.");
            }
            let mut next = None;
            ui.horizontal_wrapped(|ui| {
                for name in children {
                    if theme::button(ui, Some(icon::FOLDER), name, theme::of(ui).fg, Some(theme::of(ui).card))
                        .clicked()
                    {
                        next = Some(if self.path.is_empty() {
                            name.into()
                        } else {
                            format!("{}/{name}", self.path)
                        });
                    }
                }
            });
            ui.add_space(12.0);
            if let Some(exact) = exact {
                let path = with_query("view/folder", &[("path", exact)]);
                match cx.store.get(&path) {
                    Some(found) => {
                        grid(ui, cx, found.as_array().map(Vec::as_slice).unwrap_or_default(), &self.path)
                    }
                    None => view::waiting(ui, cx, &path),
                }
            }
            if let Some(next) = next {
                self.path = next;
            }
        });
    }
}

/// Fotos in Reihen; ein Klick öffnet sie in der Vollansicht.
fn grid(ui: &mut Ui, cx: &mut Cx, assets: &[Value], name: &str) {
    const TILE: f32 = 168.0;
    let list = photos(assets);
    ui.label(RichText::new(pages::entries(list.len())).color(theme::of(ui).muted));
    let columns = ((ui.available_width() / (TILE + 4.0)) as usize).max(1);
    for row in 0..list.len().div_ceil(columns) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), TILE), Sense::hover());
        // Nur Sichtbares laden und zeichnen.
        if !ui.is_rect_visible(rect) {
            continue;
        }
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for n in row * columns..((row + 1) * columns).min(list.len()) {
                    if view::picture(ui, cx.images, &list[n], vec2(TILE, TILE)).clicked() {
                        let (list, name) = (list.clone(), name.rsplit('/').next().unwrap_or(name).to_owned());
                        cx.run(move |app| app.open_photos(name, list, Some(n)));
                    }
                }
            });
        });
    }
}

/// „Vor einem Jahr“, „Vor 3 Jahren“ oder „Geburtstag von Anna“.
pub fn memory_title(memory: &Value) -> String {
    let data = &memory["data"];
    if memory.text("type") == "birthday" {
        return match data.text("personName") {
            "" => "Geburtstag".into(),
            name => format!("Geburtstag von {name}"),
        };
    }
    title_on(memory, &dates::iso_local(dates::now(), dates::local_offset(dates::now())))
}

/// Am Jahrestag „Vor 3 Jahren“, sonst das Datum von damals; `today` beginnt mit `JJJJ-MM-TT`.
fn title_on(memory: &Value, today: &str) -> String {
    let then = memory.text("memoryAt");
    let now = dates::year(today).parse::<i64>().ok();
    match (now, memory["data"]["year"].as_i64()) {
        (Some(now), Some(year)) if now > year && then.get(5..10) == today.get(5..10) => match now - year {
            1 => "Vor einem Jahr".into(),
            n => format!("Vor {n} Jahren"),
        },
        _ => dates::parse(then).map_or("Erinnerung".into(), |at| {
            format!("{} {}", dates::day_title(dates::day_of(at)), dates::year(then))
        }),
    }
}

/// Adresse der Erinnerungen von heute.
pub fn today() -> String {
    let now = dates::now();
    let day = dates::iso_utc(now + dates::local_offset(now));
    with_query("memories", &[("for", &day[..10])])
}

pub const STRIP: f32 = 232.0;
const CARD: egui::Vec2 = vec2(160.0, 212.0);

fn memory_card(ui: &mut Ui, images: &mut Images, memory: &Value) -> bool {
    let list = photos(&memory.list("assets")[..memory.list("assets").len().min(1)]);
    let (rect, response) = ui.allocate_exact_size(CARD, Sense::click());
    let text = memory_title(memory);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &text));
    if let Some(photo) = list.first() {
        view::paint_picture(ui, images, photo, rect, Kind::Preview);
    }
    let dark = Color32::from_black_alpha(if response.hovered() { 60 } else { 100 });
    ui.painter().rect_filled(rect, 8.0, dark);
    let at = rect.left_bottom() + vec2(12.0, -12.0);
    let galley = ui.painter().layout(text, theme::medium(15.0), Color32::WHITE, CARD.x - 24.0);
    ui.painter().galley(at - vec2(0.0, galley.size().y), galley, Color32::WHITE);
    if memory.flag("isSaved") {
        let at = rect.right_top() + vec2(-16.0, 16.0);
        theme::paint_icon(ui.painter(), at, icon::BOOKMARK_ON, 20.0, Color32::WHITE);
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// Erinnerungen von heute über den Fotos. Gibt die angeklickte zurück.
pub fn strip(ui: &mut Ui, images: &mut Images, store: &mut Store, area: Rect) -> Option<Value> {
    let list = store.get(&today())?;
    let mut out = None;
    ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
        ui.set_clip_rect(area.intersect(ui.clip_rect()));
        ScrollArea::horizontal().id_salt("erinnerungen").auto_shrink(false).show(ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                for memory in list.as_array().into_iter().flatten().filter(|m| !m.list("assets").is_empty()) {
                    if memory_card(ui, images, memory) {
                        out = Some(memory.clone());
                    }
                }
            });
        });
    });
    out
}

#[derive(Default)]
pub struct Memories {
    saved: bool,
}

impl View for Memories {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.saved, false, "Alle");
            ui.selectable_value(&mut self.saved, true, "Gemerkte");
        });
        ui.add_space(8.0);
        let mut query = vec![("order", "desc")];
        if self.saved {
            query.push(("isSaved", "true"));
        }
        let path = with_query("memories", &query);
        let Some(list) = cx.store.get(&path) else { return view::waiting(ui, cx, &path) };
        let list: Vec<&Value> =
            list.as_array().into_iter().flatten().filter(|m| !m.list("assets").is_empty()).collect();
        if list.is_empty() {
            return pages::hint(ui, "Noch keine Erinnerungen. Der Server erstellt sie jede Nacht.");
        }
        let columns = ((ui.available_width() / (CARD.x + 12.0)) as usize).max(1);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            // Der Server erstellt sie ein paar Tage im Voraus; diese stehen zuerst.
            let now = dates::now();
            let coming = |m: &Value| dates::parse(m.text("showAt")).is_some_and(|at| at > now);
            let (next, past): (Vec<&Value>, Vec<&Value>) = list.into_iter().partition(|m| coming(m));
            for (name, part) in [("Demnächst", &next), ("Bisher", &past)] {
                if !next.is_empty() && !part.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(name).font(theme::medium(15.0)));
                }
                for row in part.chunks(columns) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        for memory in row {
                            let next = ui.cursor().min;
                            if !ui.is_rect_visible(Rect::from_min_size(next, CARD)) {
                                ui.allocate_space(CARD);
                            } else if memory_card(ui, cx.images, memory) {
                                let memory = (*memory).clone();
                                cx.run(move |app| app.open_memory(&memory));
                            }
                        }
                    });
                }
            }
        });
    }
}

/// Stapel-Leiste unten in der Vollansicht. Gibt das gewählte Foto zurück.
pub fn stack_strip(
    ui: &mut Ui,
    images: &mut Images,
    stack: &Value,
    shown: Uuid,
    stage: Rect,
) -> Option<immich_cache::Photo> {
    const SIZE: f32 = 56.0;
    let list = photos(stack.list("assets"));
    let width = (SIZE + 6.0) * list.len() as f32;
    let start = (stage.center().x - width / 2.0).max(stage.left() + 70.0);
    let mut out = None;
    for (n, photo) in list.iter().enumerate() {
        let min = pos2(start + n as f32 * (SIZE + 6.0), stage.bottom() - SIZE - 14.0);
        let rect = Rect::from_min_size(min, vec2(SIZE, SIZE));
        let id = egui::Id::unique(("stapel", photo.id));
        let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        view::paint_picture(ui, images, photo, rect, Kind::Thumb);
        if photo.id == shown {
            ui.painter().rect_stroke(rect, 8.0, (3.0, Color32::WHITE), egui::StrokeKind::Outside);
        }
        if photo.id.to_string() == stack.text("primaryAssetId") {
            let font = egui::FontId::proportional(14.0);
            ui.painter().text(rect.center_bottom(), Align2::CENTER_CENTER, "•", font, Color32::WHITE);
        }
        if response.clicked() {
            out = Some(photo.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_between_are_shown() {
        let all = ["/data/library/a", "data/library/b/c", "/data/upload", "/datax"];
        let at = |p: &str| Folders { path: p.into() }.children(&all);
        assert_eq!(at(""), ["data", "datax"]);
        assert_eq!(at("data"), ["library", "upload"]);
        assert_eq!(at("data/library"), ["a", "b"]);
        assert_eq!(at("data/library/a"), Vec::<&str>::new());
    }

    #[test]
    fn memory_names() {
        let m = |year: i64| json!({ "type": "on_this_day", "memoryAt": format!("{year}-01-01T00:00:00.000Z"), "data": { "year": year } });
        assert_eq!(title_on(&m(2026), "2027-01-01"), "Vor einem Jahr");
        assert_eq!(title_on(&m(2020), "2027-01-01"), "Vor 7 Jahren");
        assert_eq!(title_on(&m(2020), "2027-01-02"), "Mi., 1. Januar 2020");
        let b = json!({ "type": "birthday", "data": { "personName": "Anna" } });
        assert_eq!(memory_title(&b), "Geburtstag von Anna");
    }
}
