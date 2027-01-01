//! Workflows: Abläufe, die der Server bei neuen Fotos selbst ausführt.

use eframe::egui::{self, Align, DragValue, Frame, Layout, RichText, ScrollArea, TextEdit, Ui, UiBuilder};
use immich_api::with_query;
use serde_json::{Map, Value, json};

use crate::store::{Call, Json};
use crate::theme::{self, icon};
use crate::view::{self, Cx, View, buttons, field, title, toggle};
use crate::{dates, pages};

const TRIGGERS: [(&str, &str); 4] = [
    ("AssetCreate", "Foto oder Video hochgeladen"),
    ("AssetMetadataExtraction", "Metadaten gelesen"),
    ("AssetOcrExtraction", "Text im Bild erkannt"),
    ("AssetTagged", "Tag hinzugefügt"),
];

fn trigger_name(key: &str) -> &str {
    TRIGGERS.iter().find(|t| t.0 == key).map_or(key, |t| t.1)
}

/// Startwerte für die Einstellungen eines Schritts, nach denselben Regeln wie im Web.
fn defaults(schema: &Value) -> Value {
    let required = schema.list("required");
    let mut out = Map::new();
    for (key, p) in schema["properties"].as_object().into_iter().flatten() {
        let set = match &p["default"] {
            Value::Null | Value::Bool(false) => false,
            Value::String(s) => !s.is_empty(),
            Value::Number(n) => n.as_f64() != Some(0.0),
            _ => true,
        };
        if set {
            out.insert(key.clone(), p["default"].clone());
        } else if required.iter().any(|r| r == key) {
            let value = match p.text("type") {
                _ if p.flag("array") => json!([]),
                "string" => json!(""),
                "integer" | "number" => json!(0),
                "boolean" => json!(false),
                "object" => defaults(p),
                _ => continue,
            };
            out.insert(key.clone(), value);
        }
    }
    Value::Object(out)
}

#[derive(Default)]
pub struct Workflows {
    /// Gerade bearbeiteter Ablauf und der Stand auf dem Server.
    draft: Option<(Value, Value)>,
}

fn upload(w: &Value) -> Value {
    json!({
        "trigger": w["trigger"], "name": w["name"], "description": w["description"],
        "enabled": w["enabled"], "logging": w["logging"], "steps": w["steps"],
    })
}

impl View for Workflows {
    fn actions(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if self.draft.is_none() && theme::text_button(ui, icon::PLUS, "Workflow erstellen").clicked() {
            cx.open(Create);
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if self.draft.is_some() {
            return self.edit(ui, cx);
        }
        let Some(list) = cx.store.get("workflows") else { return view::waiting(ui, cx, "workflows") };
        let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
        if list.is_empty() {
            return pages::hint(ui, "Workflows sortieren neue Fotos automatisch, z. B. in ein Album.");
        }
        pages::centered(ui, 760.0, |ui| {
            for w in list {
                let id = w.text("id").to_owned();
                pages::card(
                    ui,
                    if w.text("name").is_empty() { "Ohne Namen" } else { w.text("name") },
                    |ui| {
                        if !w.text("description").is_empty() {
                            ui.label(w.text("description"));
                        }
                        let steps = w.list("steps").len();
                        let steps = if steps == 1 { "1 Schritt".into() } else { format!("{steps} Schritte") };
                        view::muted(ui, format!("Wenn: {} · {steps}", trigger_name(w.text("trigger"))));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let mut on = w.flag("enabled");
                            if toggle(ui, &mut on, "Aktiv") {
                                let call = Call::patch(format!("workflows/{id}"), json!({ "enabled": on }));
                                cx.call(call.refresh("workflows"));
                            }
                            ui.label(if on { "Aktiv" } else { "Aus" });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if theme::icon_button(ui, icon::DELETE, "Löschen").clicked() {
                                    let call = Call::delete(format!("workflows/{id}")).refresh("workflows");
                                    cx.confirm(
                                        "Workflow löschen?",
                                        "Die Fotos bleiben, wie sie sind.",
                                        "Löschen",
                                        call,
                                    );
                                }
                                if theme::icon_button(ui, icon::COPY, "Duplizieren").clicked() {
                                    let mut copy = upload(w);
                                    copy["name"] = json!(format!("{} (Kopie)", w.text("name")));
                                    copy["enabled"] = json!(false);
                                    cx.call(Call::post("workflows", copy).refresh("workflows"));
                                }
                                if theme::icon_button(ui, icon::MEMORIES, "Protokoll").clicked() {
                                    cx.open(Logs(id.clone()));
                                }
                                if theme::icon_button(ui, icon::PENCIL, "Bearbeiten").clicked() {
                                    self.draft = Some((w.clone(), w.clone()));
                                }
                            });
                        });
                    },
                );
            }
        });
    }
}

impl Workflows {
    fn edit(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some((draft, saved)) = &mut self.draft else { return };
        let methods = with_query("plugins/methods", &[("trigger", draft.text("trigger"))]);
        let methods_list = cx.store.get(&methods);
        let known: &[Value] = methods_list.as_deref().and_then(Value::as_array).map_or(&[], Vec::as_slice);
        let mut leave = false;
        pages::centered(ui, 760.0, |ui| {
            ui.horizontal(|ui| {
                let changed = draft != saved;
                let yes = ui.add_enabled_ui(changed, |ui| theme::primary_button(ui, "Sichern").clicked());
                if yes.inner {
                    let call = Call::patch(format!("workflows/{}", draft.text("id")), upload(draft));
                    let sent = draft.clone();
                    cx.call(call.say("Workflow gesichert.").refresh("workflows").then(move |app, _| {
                        app.with_screen(|s: &mut Workflows| {
                            if let Some((_, saved)) = &mut s.draft {
                                *saved = sent;
                            }
                        });
                    }));
                }
                leave = ui.button(if changed { "Verwerfen" } else { "Zurück zur Liste" }).clicked();
            });
            ui.add_space(10.0);
            pages::card(ui, "Allgemein", |ui| {
                for (key, label) in [("name", "Name"), ("description", "Beschreibung")] {
                    let mut text = draft.text(key).to_owned();
                    if field(ui, label, &mut text) {
                        draft[key] = view::or_null(&text);
                    }
                }
                for (key, label, text) in [
                    ("enabled", "Aktiv", ""),
                    ("logging", "Protokoll führen", "Merkt sich, was bei jedem Foto passiert ist."),
                ] {
                    let mut on = draft.flag(key);
                    if view::switch(ui, &mut on, label, text) {
                        draft[key] = json!(on);
                    }
                }
            });
            pages::card(ui, "Auslöser", |ui| {
                let mut trigger = draft.text("trigger").to_owned();
                let options: Vec<(String, &str)> = TRIGGERS.iter().map(|t| (t.0.to_owned(), t.1)).collect();
                if view::choice(ui, "ausloeser", &mut trigger, &options) {
                    draft["trigger"] = json!(trigger);
                }
            });
            let (mut remove, mut swap) = (None, None);
            let total = draft.list("steps").len();
            for n in 0..total {
                let step = &mut draft["steps"][n];
                let method = known.iter().find(|m| m.text("key") == step.text("method"));
                let name = method.map_or(step.text("method"), |m| m.text("title")).to_owned();
                pages::card(ui, &format!("{}. {name}", n + 1), |ui| {
                    ui.horizontal(|ui| {
                        // Ohne Angabe ist ein Schritt eingeschaltet.
                        let mut on = step["enabled"].as_bool().unwrap_or(true);
                        if toggle(ui, &mut on, "Schritt aktiv") {
                            step["enabled"] = json!(on);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if theme::icon_button(ui, icon::DELETE, "Schritt entfernen").clicked() {
                                remove = Some(n);
                            }
                            if n + 1 < total && theme::icon_button(ui, icon::DOWN, "Nach unten").clicked() {
                                swap = Some((n, n + 1));
                            }
                            if n > 0 && theme::icon_button(ui, icon::UP, "Nach oben").clicked() {
                                swap = Some((n - 1, n));
                            }
                        });
                    });
                    match method {
                        Some(method) => {
                            view::muted(ui, method.text("description"));
                            ui.add_space(6.0);
                            if method["schema"].is_object() {
                                let id = egui::Id::unique(("schritt", n));
                                let mut config = step["config"].clone();
                                if !config.is_object() {
                                    config = json!({});
                                }
                                form(ui, cx, &method["schema"], &mut config, id);
                                if step["config"].is_object() || config != json!({}) {
                                    step["config"] = config;
                                }
                            }
                        }
                        None if methods_list.is_some() => {
                            ui.colored_label(
                                theme::of(ui).danger,
                                "Passt nicht zum Auslöser oder ist nicht installiert.",
                            );
                        }
                        None => view::muted(ui, "Lädt …"),
                    }
                });
            }
            if let (Some(n), Some(steps)) = (remove, draft["steps"].as_array_mut()) {
                steps.remove(n);
            }
            if let (Some((a, b)), Some(steps)) = (swap, draft["steps"].as_array_mut()) {
                steps.swap(a, b);
            }
            ui.menu_button(RichText::new("+ Schritt hinzufügen").font(theme::medium(14.0)), |ui| {
                ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for method in known {
                        let button =
                            ui.button(method.text("title")).on_hover_text(method.text("description"));
                        if button.clicked()
                            && let Some(steps) = draft["steps"].as_array_mut()
                        {
                            let config = defaults(&method["schema"]);
                            steps.push(json!({ "method": method["key"], "config": config, "enabled": true }));
                            ui.close();
                        }
                    }
                });
            });
            ui.add_space(20.0);
        });
        if leave {
            self.draft = None;
        }
    }
}

/// Formular aus der Beschreibung, die das Plugin mitliefert.
fn form(ui: &mut Ui, cx: &mut Cx, schema: &Value, config: &mut Value, id: egui::Id) {
    let Some(properties) = schema["properties"].as_object() else { return };
    let mut list: Vec<(&String, &Value)> = properties.iter().collect();
    list.sort_by_key(|(_, p)| p["uiHint"]["order"].as_i64().unwrap_or(0));
    for (key, p) in list {
        let label = if p.text("title").is_empty() { key } else { p.text("title") };
        let id = id.with(key);
        if p.text("type") == "object" {
            ui.label(RichText::new(label).font(theme::medium(14.0)));
            // Erst eintragen, wenn wirklich etwas gewählt ist: Ansehen ist keine Änderung.
            let mut inner = config.get(key).filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));
            ui.indent(id, |ui| form(ui, cx, p, &mut inner, id));
            if config.get(key).is_some() || inner != json!({}) {
                config[key] = inner;
            }
            continue;
        }
        if p.text("type") == "boolean" && !p.flag("array") {
            let mut on = config[key].as_bool().unwrap_or(p.flag("default"));
            if view::switch(ui, &mut on, label, p.text("description")) {
                config[key] = json!(on);
            }
            continue;
        }
        ui.label(RichText::new(label).size(13.0));
        if !p.text("description").is_empty() {
            view::muted(ui, p.text("description"));
        }
        let options = match p["uiHint"].text("type") {
            "AlbumId" => {
                let albums = cx.data.albums.iter().flatten();
                Some(albums.map(|a| (a.id.to_string(), a.album_name.clone())).collect::<Vec<_>>())
            }
            "PersonId" => {
                let people = cx.data.people.iter().flatten();
                let named =
                    people.filter_map(|p| Some((p.id.to_string(), crate::people::name_of(p)?.to_owned())));
                Some(named.collect())
            }
            hint @ ("TagId" | "TagValue") => {
                let tags = cx.store.get("tags");
                let key = if hint == "TagId" { "id" } else { "value" };
                let tags = tags.as_deref().and_then(Value::as_array).into_iter().flatten();
                Some(tags.map(|t| (t.text(key).to_owned(), t.text("value").to_owned())).collect())
            }
            _ => p["enum"].as_array().map(|list| {
                list.iter().filter_map(Value::as_str).map(|t| (t.to_owned(), t.to_owned())).collect()
            }),
        };
        let missing = config.get(key).is_none();
        let value = &mut config[key];
        match (options, p.flag("array")) {
            (Some(options), many) => pick(ui, id, &options, value, many),
            (None, true) => {
                let list: Vec<&str> =
                    value.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let mut text = list.join("\n");
                let edit = TextEdit::multiline(&mut text).desired_rows(2).hint_text("Eine Angabe pro Zeile");
                if ui.add(edit).changed() {
                    *value = json!(text.split('\n').collect::<Vec<_>>());
                }
            }
            (None, false) if matches!(p.text("type"), "number" | "integer") => {
                let mut n = value.as_f64().unwrap_or_default();
                let low = p["minimum"].as_f64().unwrap_or(f64::MIN);
                let high = p["maximum"].as_f64().unwrap_or(f64::MAX);
                let whole = p.text("type") == "integer";
                let drag = DragValue::new(&mut n).range(low..=high).speed(if whole { 1.0 } else { 0.01 });
                if ui.add(drag.max_decimals(if whole { 0 } else { 4 })).changed() {
                    *value = if whole { json!(n.round() as i64) } else { json!(n) };
                }
            }
            (None, false) => {
                let mut text = value.as_str().unwrap_or_default().to_owned();
                if ui.add(TextEdit::singleline(&mut text).desired_width(f32::INFINITY)).changed() {
                    *value = json!(text);
                }
            }
        }
        if missing
            && value.is_null()
            && let Some(config) = config.as_object_mut()
        {
            config.remove(key);
        }
        ui.add_space(6.0);
    }
}

fn pick(ui: &mut Ui, id: egui::Id, options: &[(String, String)], value: &mut Value, many: bool) {
    let has = |value: &Value, key: &str| match value {
        Value::Array(list) => list.iter().any(|v| v == key),
        other => other == key,
    };
    let chosen: Vec<&str> = options.iter().filter(|o| has(value, &o.0)).map(|o| o.1.as_str()).collect();
    let text = if chosen.is_empty() { "Auswählen …".into() } else { chosen.join(", ") };
    egui::ComboBox::from_id_salt(id).selected_text(text).width(300.0).show_ui(ui, |ui| {
        for (key, name) in options {
            let on = has(value, key);
            if many {
                let mut tick = on;
                if ui.checkbox(&mut tick, name).changed() {
                    if !value.is_array() {
                        *value = json!([]);
                    }
                    if let Some(list) = value.as_array_mut() {
                        if tick { list.push(json!(key)) } else { list.retain(|v| v != key) }
                    }
                }
            } else if ui.selectable_label(on, name).clicked() {
                *value = json!(key);
            }
        }
    });
}

/// Neuer Ablauf: leer oder aus einer Vorlage.
struct Create;

impl View for Create {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, "Workflow erstellen");
        let templates = cx.store.get("plugins/templates");
        let empty = json!({ "title": "Leerer Workflow", "description": "Schritte selbst zusammenstellen", "trigger": "AssetCreate", "steps": [] });
        let list = templates.as_deref().and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            for t in std::iter::once(&empty).chain(list) {
                let c = theme::of(ui);
                let response = ui.scope_builder(UiBuilder::new().sense(egui::Sense::click()), |ui| {
                    let fill = if ui.response().hovered() { c.hover } else { c.card };
                    Frame::new().fill(fill).corner_radius(12).inner_margin(12).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(RichText::new(t.text("title")).font(theme::medium(14.0)))
                                .selectable(false),
                        );
                        ui.add(
                            egui::Label::new(RichText::new(t.text("description")).size(13.0).color(c.muted))
                                .selectable(false),
                        );
                    });
                });
                if response.response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    let steps: Vec<Value> = t
                        .list("steps")
                        .iter()
                        .map(|s| {
                            let on = s["enabled"].as_bool().unwrap_or(true);
                            let config =
                                if s["config"].is_object() { s["config"].clone() } else { json!({}) };
                            json!({ "method": s["method"], "config": config, "enabled": on })
                        })
                        .collect();
                    let name = if steps.is_empty() { "Neuer Workflow" } else { t.text("title") };
                    let body =
                        json!({ "trigger": t["trigger"], "name": name, "enabled": false, "steps": steps });
                    let call = Call::post("workflows", body).refresh("workflows").then(|app, made| {
                        let made = made.clone();
                        app.with_screen(|s: &mut Workflows| s.draft = Some((made.clone(), made)));
                    });
                    cx.submit(call);
                }
                ui.add_space(6.0);
            }
        });
        ui.add_space(8.0);
        if ui.button("Abbrechen").clicked() {
            cx.close();
        }
    }
}

struct Logs(String);

impl View for Logs {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, "Protokoll");
        let path = format!("workflows/{}/logs", self.0);
        match cx.store.get(&path) {
            None => view::waiting(ui, cx, &path),
            Some(list) => {
                let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
                if list.is_empty() {
                    view::muted(
                        ui,
                        "Noch nichts passiert. Das Protokoll muss beim Workflow eingeschaltet sein.",
                    );
                }
                ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                    for entry in list {
                        let c = theme::of(ui);
                        let (text, color) = match entry.text("result") {
                            "completed" => ("Fertig", c.ok),
                            "halted" => ("Angehalten", c.warn),
                            _ => ("Fehler", c.danger),
                        };
                        ui.horizontal(|ui| {
                            ui.colored_label(color, text);
                            ui.label(dates::short(entry.text("at")));
                        });
                    }
                });
            }
        }
        if !buttons(ui, cx, "Aktualisieren", true) {
            return;
        }
        cx.store.refresh("workflows/");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_steps_start_like_in_the_web() {
        let schema = json!({
            "required": ["albums", "name", "inner"],
            "properties": {
                "albums": { "type": "string", "array": true },
                "name": { "type": "string" },
                "mode": { "type": "string", "default": "all" },
                "note": { "type": "string" },
                "inner": { "type": "object", "required": ["n"], "properties": { "n": { "type": "number" } } },
            },
        });
        let wanted = json!({ "albums": [], "name": "", "mode": "all", "inner": { "n": 0 } });
        assert_eq!(defaults(&schema), wanted);
        assert_eq!(defaults(&Value::Null), json!({}));
    }
}
