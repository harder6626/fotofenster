//! Verwaltung: Benutzer, externe Bibliotheken, Server-Einstellungen und Wartung.

use std::collections::HashMap;
use std::sync::OnceLock;

use eframe::egui::{self, Align, CollapsingHeader, DragValue, Layout, RichText, ScrollArea, TextEdit, Ui};
use immich_api::types::User;
use immich_api::{segment, with_query};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::pages::{self, card, centered};
use crate::store::{Call, Json};
use crate::theme::{self, icon};
use crate::view::{self, Cx, View, buttons, field, or_null, secret, split_lines, switch, title};
use crate::{dates, social};

const GIB: f64 = (1u64 << 30) as f64;
const USERS: &str = "admin/users?withDeleted=true";

pub struct Users;

impl View for Users {
    fn actions(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if theme::text_button(ui, icon::PLUS, "Benutzer anlegen").clicked() {
            cx.open(UserWindow::new(None));
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some(list) = cx.store.get(USERS) else { return view::waiting(ui, cx, USERS) };
        let me = cx.data.me.as_ref().map(|m| m.id);
        centered(ui, 860.0, |ui| {
            for value in list.as_array().into_iter().flatten() {
                let Ok(user) = serde_json::from_value::<User>(value.clone()) else { continue };
                let path = format!("admin/users/{}", user.id);
                ui.horizontal(|ui| {
                    social::person_row(ui, cx.images, &user);
                    if user.is_admin {
                        ui.colored_label(theme::of(ui).primary, "Administrator");
                    }
                    let used = theme::bytes(value.number("quotaUsageInBytes"));
                    view::muted(
                        ui,
                        match value["quotaSizeInBytes"].as_u64() {
                            Some(size) => format!("{used} von {}", theme::bytes(size)),
                            None => used,
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !value["deletedAt"].is_null() {
                            if ui.button("Wiederherstellen").clicked() {
                                let call = Call::post(format!("{path}/restore"), Value::Null);
                                cx.call(call.say("Benutzer wiederhergestellt.").refresh("admin/users"));
                            }
                            ui.colored_label(theme::of(ui).danger, "Wird gelöscht");
                            return;
                        }
                        // Sich selbst kann man nicht löschen.
                        if Some(user.id) != me && theme::icon_button(ui, icon::DELETE, "Löschen").clicked() {
                            cx.open(DeleteUser { user: user.clone(), now: false, typed: String::new() });
                        }
                        if theme::icon_button(ui, icon::PENCIL, "Bearbeiten").clicked() {
                            cx.open(UserWindow::new(Some(value)));
                        }
                    });
                });
                ui.separator();
            }
        });
    }
}

struct UserWindow {
    id: Option<String>,
    email: String,
    name: String,
    label: String,
    password: String,
    again: String,
    quota: String,
    must_change: bool,
    admin: bool,
    notify: bool,
    reset_pin: bool,
}

impl UserWindow {
    fn new(user: Option<&Value>) -> Self {
        let text = |key| user.map(|u| u.text(key)).unwrap_or_default().to_owned();
        let quota = user.and_then(|u| u["quotaSizeInBytes"].as_f64());
        Self {
            id: user.map(|u| u.text("id").to_owned()),
            email: text("email"),
            name: text("name"),
            label: text("storageLabel"),
            password: String::new(),
            again: String::new(),
            quota: quota.map_or(String::new(), |q| number_text(q / GIB)),
            must_change: user.is_none(),
            admin: user.is_some_and(|u| u.flag("isAdmin")),
            notify: false,
            reset_pin: false,
        }
    }

    /// `None`, wenn eine Angabe nicht passt.
    fn body(&self) -> Option<Value> {
        let quota = match self.quota.trim() {
            "" => Value::Null,
            text => {
                let n = text.replace(',', ".").parse::<f64>().ok().filter(|n| *n >= 0.0)?;
                json!((n * GIB).round() as u64)
            }
        };
        let new = self.id.is_none();
        let password = self.password.chars().count() >= 8 && self.password == self.again;
        let keep = !new && self.password.is_empty() && self.again.is_empty();
        if !self.email.contains('@') || self.name.trim().is_empty() || !(password || keep) {
            return None;
        }
        let mut body = json!({
            "email": self.email.trim(), "name": self.name.trim(), "storageLabel": or_null(&self.label),
            "quotaSizeInBytes": quota, "isAdmin": self.admin,
        });
        if !keep {
            body["password"] = json!(self.password);
            body["shouldChangePassword"] = json!(self.must_change);
        }
        if new {
            body["notify"] = json!(self.notify);
        } else if self.reset_pin {
            body["pinCode"] = Value::Null;
        }
        Some(body)
    }
}

fn number_text(n: f64) -> String {
    let text = format!("{n:.2}");
    text.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
}

impl View for UserWindow {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let new = self.id.is_none();
        title(ui, if new { "Benutzer anlegen" } else { "Benutzer bearbeiten" });
        let height = ui.ctx().content_rect().height() - 230.0;
        ScrollArea::vertical().max_height(height).show(ui, |ui| {
            field(ui, "E-Mail", &mut self.email);
            field(ui, "Name", &mut self.name);
            secret(
                ui,
                if new { "Passwort" } else { "Neues Passwort (leer = unverändert)" },
                &mut self.password,
            );
            secret(ui, "Passwort wiederholen", &mut self.again);
            view::muted(ui, "Mindestens 8 Zeichen.");
            switch(ui, &mut self.must_change, "Passwort bei der nächsten Anmeldung ändern", "");
            field(ui, "Speicherplatz in GiB (leer = unbegrenzt)", &mut self.quota);
            field(ui, "Ordnername auf dem Server (freiwillig)", &mut self.label);
            switch(ui, &mut self.admin, "Administrator", "Darf den ganzen Server verwalten.");
            if !new {
                switch(ui, &mut self.reset_pin, "PIN-Code zurücksetzen", "");
            } else if cx.store.get("server/features").is_some_and(|f| f.flag("email")) {
                switch(ui, &mut self.notify, "Per E-Mail benachrichtigen", "");
            }
        });
        let body = self.body();
        if buttons(ui, cx, "Sichern", body.is_some())
            && let Some(body) = body
        {
            let call = match &self.id {
                Some(id) => Call::patch(format!("admin/users/{id}"), body).say("Benutzer gesichert."),
                None => Call::post("admin/users", body).say("Benutzer angelegt."),
            };
            cx.submit(call.what("Benutzer").refresh("admin/users"));
        }
    }
}

struct DeleteUser {
    user: User,
    now: bool,
    typed: String,
}

impl View for DeleteUser {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, "Benutzer löschen?");
        let days = cx.store.get("server/config").map_or(7, |c| c.number("userDeleteDelay"));
        ui.label(format!(
            "{} und alle Fotos dieses Kontos werden in {days} Tagen gelöscht. Bis dahin geht „Wiederherstellen“.",
            self.user.label()
        ));
        ui.add_space(6.0);
        switch(ui, &mut self.now, "Sofort und endgültig löschen", "Das lässt sich nicht rückgängig machen.");
        if self.now {
            field(ui, "Gib zur Sicherheit die E-Mail des Kontos ein", &mut self.typed);
        }
        let ready = !self.now || self.typed.trim() == self.user.email;
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.add_enabled_ui(ready, |ui| theme::danger_button(ui, "Löschen").clicked()).inner {
                let body = json!({ "force": self.now });
                let call = Call::delete_with(format!("admin/users/{}", self.user.id), body);
                cx.submit(call.say("Benutzer wird gelöscht.").refresh("admin/users"));
            }
            if ui.button("Abbrechen").clicked() {
                cx.close();
            }
        });
    }
}

pub struct Libraries;

impl View for Libraries {
    fn actions(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if theme::text_button(ui, icon::PLUS, "Bibliothek anlegen").clicked() {
            cx.open(LibraryWindow::new(None));
        }
        if theme::text_button(ui, icon::REFRESH, "Alle durchsuchen").clicked() {
            let body = json!({ "command": "start", "force": false });
            cx.call(Call::put("jobs/library", body).say("Suche gestartet."));
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some(list) = cx.store.get("libraries") else { return view::waiting(ui, cx, "libraries") };
        let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
        if list.is_empty() {
            return pages::hint(
                ui,
                "Externe Bibliotheken zeigen Fotos, die schon in einem Ordner auf dem Server liegen.",
            );
        }
        let users = cx.store.get(USERS);
        centered(ui, 760.0, |ui| {
            for l in list {
                let id = l.text("id").to_owned();
                card(ui, l.text("name"), |ui| {
                    let owner = users.as_deref().and_then(Value::as_array).into_iter().flatten();
                    let owner = owner.filter(|u| u["id"] == l["ownerId"]).map(|u| u.text("name")).next();
                    view::muted(ui, format!("Besitzer: {}", owner.unwrap_or("–")));
                    let stats = cx.store.get(&format!("libraries/{id}/statistics"));
                    if let Some(s) = stats {
                        let n = |k: &str| crate::thousands(s.number(k) as u32);
                        let size = theme::bytes(s.number("usage"));
                        ui.label(format!("{} Fotos · {} Videos · {size}", n("photos"), n("videos")));
                    }
                    for path in l.list("importPaths").iter().filter_map(Value::as_str) {
                        ui.label(RichText::new(path).monospace().size(12.5));
                    }
                    let last = l["refreshedAt"].as_str().map_or("noch nie".into(), dates::short);
                    view::muted(ui, format!("Zuletzt durchsucht: {last}"));
                    ui.horizontal(|ui| {
                        if ui.button("Jetzt durchsuchen").clicked() {
                            let call = Call::post(format!("libraries/{id}/scan"), Value::Null);
                            cx.call(call.say("Suche gestartet.").refresh("libraries"));
                        }
                        if ui.button("Bearbeiten").clicked() {
                            cx.open(LibraryWindow::new(Some(l)));
                        }
                        if ui.button("Löschen").clicked() {
                            let call = Call::delete(format!("libraries/{id}")).refresh("libraries");
                            let text = "Die Fotos verschwinden aus Immich. Die Dateien im Ordner bleiben.";
                            let call = call.say("Bibliothek gelöscht.").then(|app, _| app.photos_changed());
                            cx.confirm(format!("„{}“ löschen?", l.text("name")), text, "Löschen", call);
                        }
                    });
                });
            }
        });
    }
}

struct LibraryWindow {
    id: Option<String>,
    owner: String,
    name: String,
    paths: String,
    ignore: String,
    /// Antwort der Prüfung
    checked: Option<Value>,
}

impl LibraryWindow {
    fn new(library: Option<&Value>) -> Self {
        let text = |key| library.map(|l| l.text(key)).unwrap_or_default().to_owned();
        let lines = |key| {
            let list = library.map(|l| l.list(key)).unwrap_or_default();
            list.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")
        };
        Self {
            id: library.map(|l| l.text("id").to_owned()),
            owner: text("ownerId"),
            name: text("name"),
            paths: lines("importPaths"),
            ignore: lines("exclusionPatterns"),
            checked: None,
        }
    }
}

impl View for LibraryWindow {
    fn width(&self) -> f32 {
        540.0
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, if self.id.is_some() { "Bibliothek bearbeiten" } else { "Bibliothek anlegen" });
        if self.id.is_none() {
            let users = cx.store.get(USERS);
            let options: Vec<(String, &str)> = users
                .as_deref()
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|u| u["deletedAt"].is_null())
                .map(|u| (u.text("id").to_owned(), u.text("name")))
                .collect();
            if self.owner.is_empty()
                && let Some(me) = &cx.data.me
            {
                self.owner = me.id.to_string();
            }
            ui.horizontal(|ui| {
                ui.label("Besitzer");
                view::choice(ui, "besitzer", &mut self.owner, &options);
            });
            view::muted(ui, "Der Besitzer lässt sich später nicht mehr ändern.");
        }
        field(ui, "Name", &mut self.name);
        let changed =
            view::lines(ui, "Ordner auf dem Server (einer pro Zeile)", &mut self.paths, "/mnt/fotos");
        view::lines(ui, "Auslassen (Muster, eines pro Zeile)", &mut self.ignore, "**/Thumbs/**");
        if changed {
            self.checked = None;
        }
        for path in self.checked.iter().flat_map(|c| c.list("importPaths")) {
            let c = theme::of(ui);
            let (color, text) =
                if path.flag("isValid") { (c.ok, "in Ordnung") } else { (c.danger, path.text("message")) };
            ui.colored_label(color, format!("{}: {text}", path.text("importPath")));
        }
        let body = json!({
            "name": self.name.trim(),
            "importPaths": split_lines(&self.paths), "exclusionPatterns": split_lines(&self.ignore),
        });
        if let Some(id) = &self.id
            && ui.button("Ordner prüfen").clicked()
        {
            let check =
                json!({ "importPaths": body["importPaths"], "exclusionPatterns": body["exclusionPatterns"] });
            let window = cx.window;
            let call = Call::post(format!("libraries/{id}/validate"), check).what("Prüfen");
            let (id, body) = (id.clone(), body.clone());
            cx.call(call.then(move |app, answer| {
                // Das Fenster gegen eines mit Ergebnis tauschen, Getipptes bleibt.
                if let Some(w) = app.windows.iter_mut().find(|w| Some(w.id) == window) {
                    let library = json!({
                        "id": id, "name": body["name"], "importPaths": body["importPaths"],
                        "exclusionPatterns": body["exclusionPatterns"],
                    });
                    w.view = Box::new(Self { checked: Some(answer.clone()), ..Self::new(Some(&library)) });
                }
            }));
        }
        if buttons(ui, cx, "Sichern", !self.name.trim().is_empty()) {
            let call = match &self.id {
                Some(id) => Call::patch(format!("libraries/{id}"), body),
                None => {
                    let mut body = body;
                    body["ownerId"] = json!(self.owner);
                    Call::post("libraries", body)
                }
            };
            cx.submit(call.what("Bibliothek").say("Bibliothek gesichert.").refresh("libraries"));
        }
    }
}

/// Beschreibung eines Feldes, erzeugt aus der API-Beschreibung und den Texten der Web-App.
#[derive(Deserialize)]
struct Setting {
    path: String,
    kind: String,
    title: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    null: bool,
    #[serde(default)]
    secret: bool,
    #[serde(default)]
    options: Vec<(Value, String)>,
    min: Option<f64>,
    max: Option<f64>,
}

#[derive(Deserialize)]
struct Group {
    title: String,
    fields: Vec<Setting>,
}

fn groups() -> &'static [Group] {
    static LIST: OnceLock<Vec<Group>> = OnceLock::new();
    LIST.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/einstellungen.json")).expect("eingebaute Beschriftungen")
    })
}

const CONFIG: &str = "admin/config";

#[derive(Default)]
pub struct ServerSettings {
    draft: Option<(Value, Value)>,
    /// Gerade getippter Text für Zahlen und Listen.
    typed: HashMap<String, String>,
    search: String,
}

fn at<'a>(config: &'a mut Value, path: &str) -> &'a mut Value {
    path.split('.').fold(config, |v, key| &mut v[key])
}

fn read<'a>(config: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(config, |v, key| &v[key])
}

impl ServerSettings {
    fn setting(&mut self, ui: &mut Ui, s: &Setting, draft: &mut Value, locked: bool) {
        // Ältere Server kennen das Feld evtl. nicht; Unbekanntes nie mitschicken.
        let value = at(draft, &s.path);
        ui.add_enabled_ui(!locked, |ui| {
            if s.kind == "boolean" {
                let mut on = value.as_bool().unwrap_or_default();
                if switch(ui, &mut on, &s.title, &s.text) {
                    *value = json!(on);
                }
                return;
            }
            ui.add(egui::Label::new(&s.title).wrap());
            if !s.text.is_empty() {
                view::muted(ui, s.text.as_str());
            }
            match s.kind.as_str() {
                "array" if !s.options.is_empty() => {
                    ui.horizontal_wrapped(|ui| {
                        for (option, name) in &s.options {
                            let mut on = value.as_array().is_some_and(|l| l.contains(option));
                            if ui.checkbox(&mut on, name).changed()
                                && let Some(list) = value.as_array_mut()
                            {
                                if on { list.push(option.clone()) } else { list.retain(|v| v != option) }
                            }
                        }
                    });
                }
                _ if !s.options.is_empty() => {
                    let options: Vec<(Value, &str)> =
                        s.options.iter().map(|o| (o.0.clone(), o.1.as_str())).collect();
                    view::choice(ui, &s.path, value, &options);
                }
                "array" => {
                    let list = value.as_array().into_iter().flatten().filter_map(Value::as_str);
                    let text = self
                        .typed
                        .entry(s.path.clone())
                        .or_insert_with(|| list.collect::<Vec<_>>().join("\n"));
                    let edit = TextEdit::multiline(text).desired_rows(2).desired_width(f32::INFINITY);
                    if ui.add(edit).changed() {
                        *value = json!(split_lines(text));
                    }
                }
                "integer" | "number" => {
                    let whole = s.kind == "integer";
                    let mut n = value.as_f64().unwrap_or_default();
                    let range = s.min.unwrap_or(-1e15)..=s.max.unwrap_or(1e15);
                    let drag = DragValue::new(&mut n).range(range).speed(if whole { 0.2 } else { 0.01 });
                    if ui.add(drag.max_decimals(if whole { 0 } else { 4 })).changed() {
                        *value = if whole { json!(n.round() as i64) } else { json!(n) };
                    }
                }
                _ => {
                    let mut text = value.as_str().unwrap_or_default().to_owned();
                    let long = s.path.starts_with("templates.") || s.path == "theme.customCss";
                    let edit = if long {
                        TextEdit::multiline(&mut text).desired_rows(4)
                    } else {
                        TextEdit::singleline(&mut text).password(s.secret)
                    };
                    if ui.add(edit.desired_width(f32::INFINITY)).changed() {
                        *value = if s.null && text.is_empty() { Value::Null } else { json!(text) };
                    }
                }
            }
        });
        if locked {
            ui.colored_label(theme::of(ui).warn, "Auf dem Server fest vorgegeben (Konfigurationsdatei).");
        }
        ui.add_space(10.0);
    }
}

impl View for ServerSettings {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if self.draft.is_none() {
            let Some(config) = cx.store.get(CONFIG) else { return view::waiting(ui, cx, CONFIG) };
            self.draft = Some(((*config).clone(), (*config).clone()));
        }
        let Some((mut draft, saved)) = self.draft.take() else { return };
        let fixed = cx.store.get("admin/config/fields");
        let locked: Vec<&str> = fixed
            .as_deref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|f| f["isEditable"] == false)
            .map(|f| f.text("key"))
            .collect();
        let mut undo = false;
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.search).hint_text("Einstellung suchen").desired_width(260.0),
            );
            let changed = draft != saved;
            if ui.add_enabled_ui(changed, |ui| theme::primary_button(ui, "Sichern").clicked()).inner {
                let call =
                    Call::put(CONFIG, draft.clone()).what("Einstellungen").say("Einstellungen gesichert.");
                let sent = draft.clone();
                cx.call(call.refresh(CONFIG).refresh("server/").then(move |app, answer| {
                    let now = if answer.is_object() { answer.clone() } else { sent.clone() };
                    app.with_screen(|s: &mut ServerSettings| {
                        if let Some((draft, saved)) = &mut s.draft {
                            // Inzwischen Getipptes nicht verwerfen.
                            if *draft == sent {
                                *draft = now.clone();
                                s.typed.clear();
                            }
                            *saved = now;
                        }
                    });
                }));
            }
            undo = changed && ui.button("Verwerfen").clicked();
        });
        ui.add_space(8.0);
        let search = self.search.trim().to_lowercase();
        let defaults = cx.store.get("admin/config/defaults");
        centered(ui, 800.0, |ui| {
            for group in groups() {
                let fits = |s: &&Setting| {
                    let leaf = s.path.rsplit('.').next().unwrap_or_default();
                    let value = read(&saved, parent(&s.path)).get(leaf);
                    value.is_some_and(|v| s.null || !v.is_null())
                };
                let named = group.title.to_lowercase().contains(&search);
                let hits = |s: &&Setting| {
                    named
                        || s.title.to_lowercase().contains(&search)
                        || s.text.to_lowercase().contains(&search)
                };
                let fields: Vec<&Setting> = group.fields.iter().filter(fits).filter(hits).collect();
                if fields.is_empty() {
                    continue;
                }
                let edited = fields.iter().any(|s| read(&draft, &s.path) != read(&saved, &s.path));
                let name = if edited { format!("{} •", group.title) } else { group.title.clone() };
                let header = CollapsingHeader::new(RichText::new(name).font(theme::medium(15.0)));
                let open = (!search.is_empty()).then_some(true);
                header.id_salt(&group.title).open(open).show(ui, |ui| {
                    let mut last = "";
                    for s in &fields {
                        // Zwischenüberschrift, wenn ein Bereich mehrere Teile hat.
                        let part = parent(&s.path);
                        if part != last && part.contains('.') && !part.starts_with("job.") {
                            ui.add_space(4.0);
                            ui.label(RichText::new(part_name(part)).font(theme::medium(14.0)));
                        }
                        last = part;
                        let fixed =
                            locked.iter().any(|k| *k == s.path || s.path.starts_with(&format!("{k}.")));
                        self.setting(ui, s, &mut draft, fixed);
                    }
                    if let Some(defaults) = &defaults
                        && ui.button("Auf Standard zurücksetzen").clicked()
                    {
                        for s in &fields {
                            if !locked.contains(&s.path.as_str()) {
                                *at(&mut draft, &s.path) = read(defaults, &s.path).clone();
                                self.typed.remove(&s.path);
                            }
                        }
                    }
                    extras(ui, cx, &group.title, &draft);
                    ui.add_space(8.0);
                });
                ui.add_space(4.0);
            }
            ui.add_space(20.0);
        });
        if undo {
            draft = saved.clone();
            self.typed.clear();
        }
        self.draft = Some((draft, saved));
    }
}

fn parent(path: &str) -> &str {
    path.rsplit_once('.').map_or("", |p| p.0)
}

fn part_name(part: &str) -> &str {
    match part.rsplit('.').next().unwrap_or(part) {
        "thumbnail" => "Vorschaubilder",
        "preview" => "Große Vorschau",
        "fullsize" => "Volle Größe",
        "realtime" => "Umwandeln beim Abspielen",
        "clip" => "Intelligente Suche",
        "duplicateDetection" => "Duplikate finden",
        "facialRecognition" => "Gesichter",
        "ocr" => "Texterkennung",
        "availabilityChecks" => "Erreichbarkeit prüfen",
        "faces" => "Gesichter aus Dateien",
        "scan" => "Regelmäßig durchsuchen",
        "watch" => "Ordner beobachten",
        "database" => "Datenbank",
        "smtp" => "E-Mail (SMTP)",
        "transport" => "Mail-Server",
        "apprise" => "Apprise",
        "missingFiles" => "Fehlende Dateien",
        "untrackedFiles" => "Unbekannte Dateien",
        "checksumFiles" => "Prüfsummen",
        "email" => "E-Mail",
        other => other,
    }
}

/// Testknöpfe, die es auch im Web gibt.
fn extras(ui: &mut Ui, cx: &mut Cx, group: &str, draft: &Value) {
    match group {
        "Benachrichtigungen" if ui.button("Test-E-Mail senden").clicked() => {
            let body = draft["notifications"]["smtp"].clone();
            let call = Call::post("admin/notifications/test-email", body).what("Test-E-Mail");
            cx.call(call.say("Test-E-Mail gesendet. Schau in dein Postfach."));
        }
        "Speichervorlage" => {
            let template = draft["storageTemplate"].text("template");
            let body = json!({ "template": template });
            if let Some(preview) = cx.store.post("admin/config/storage-template/preview", &body) {
                view::muted(ui, format!("Beispiel: {}", preview.text("preview")));
            }
        }
        _ => {}
    }
}

const JOBS: [(&str, &str); 7] = [
    ("backup-database", "Datenbank jetzt sichern"),
    ("person-cleanup", "Personen ohne Fotos entfernen"),
    ("tag-cleanup", "Tags ohne Fotos entfernen"),
    ("user-cleanup", "Gelöschte Benutzer aufräumen"),
    ("memory-create", "Erinnerungen erstellen"),
    ("memory-cleanup", "Alte Erinnerungen aufräumen"),
    ("integrity-missing-files", "Nach fehlenden Dateien suchen"),
];

/// Sicherungen der Datenbank, Dateiprüfung und einmalige Aufgaben.
#[derive(Default)]
pub struct Maintenance {
    report: Option<&'static str>,
}

const REPORTS: [(&str, &str, &str, &str); 3] = [
    (
        "missing_file",
        "Fehlende Dateien",
        "In der Datenbank, aber nicht auf der Festplatte",
        "integrity-missing-files",
    ),
    (
        "untracked_file",
        "Unbekannte Dateien",
        "Auf der Festplatte, aber nicht in der Datenbank",
        "integrity-untracked-files",
    ),
    (
        "checksum_mismatch",
        "Veränderte Dateien",
        "Inhalt passt nicht mehr zur Prüfsumme",
        "integrity-checksum-mismatch",
    ),
];

fn job(name: &str) -> Call {
    Call::post("jobs", json!({ "name": name })).what("Aufgabe").say("Aufgabe gestartet.")
}

impl View for Maintenance {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        centered(ui, 800.0, |ui| {
            card(ui, "Sicherungen der Datenbank", |ui| self.dumps(ui, cx));
            card(ui, "Dateien prüfen", |ui| self.integrity(ui, cx));
            card(ui, "Aufgaben einmal starten", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (name, text) in JOBS {
                        if ui.button(text).clicked() {
                            cx.call(job(name));
                        }
                    }
                });
            });
        });
    }
}

impl Maintenance {
    fn dumps(&mut self, ui: &mut Ui, cx: &mut Cx) {
        const PATH: &str = "admin/database-backups";
        view::muted(ui, "Enthält Alben, Personen und Einstellungen, aber NICHT die Fotos selbst.");
        if ui.button("Jetzt sichern").clicked() {
            cx.call(job("backup-database").refresh(PATH));
        }
        let Some(answer) = cx.store.live(PATH, std::time::Duration::from_secs(10)) else {
            return view::muted(ui, cx.store.error(PATH).unwrap_or("Lädt …"));
        };
        let mut list: Vec<&Value> = answer.list("backups").iter().collect();
        list.sort_by(|a, b| b.text("filename").cmp(a.text("filename")));
        if list.is_empty() {
            view::muted(ui, "Noch keine Sicherung vorhanden.");
        }
        for file in list {
            ui.horizontal(|ui| {
                let name = file.text("filename").to_owned();
                ui.add(egui::Label::new(&name).truncate());
                view::muted(ui, theme::bytes(file.number("filesize")));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::icon_button(ui, icon::DELETE, "Löschen").clicked() {
                        let call = Call::delete_with(PATH, json!({ "backups": [name] })).refresh(PATH);
                        let text = format!("„{name}“ wird vom Server gelöscht.");
                        cx.confirm("Sicherung löschen?", text, "Löschen", call);
                    }
                    if theme::icon_button(ui, icon::DOWNLOAD, "Auf diesen Mac laden").clicked() {
                        let path = format!("{PATH}/{}", segment(&name));
                        cx.run(move |app| app.backend.save(path, name));
                    }
                });
            });
        }
    }

    fn integrity(&mut self, ui: &mut Ui, cx: &mut Cx) {
        const PATH: &str = "admin/integrity/summary";
        let summary = cx.store.get(PATH);
        for (key, name, text, task) in REPORTS {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(name);
                    view::muted(ui, text);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Prüfen").clicked() {
                        cx.call(job(task).refresh("admin/integrity"));
                    }
                    if let Some(summary) = &summary {
                        let n = summary.number(key);
                        let color = if n > 0 { theme::of(ui).warn } else { theme::of(ui).ok };
                        if ui.button(RichText::new(crate::thousands(n as u32)).color(color)).clicked() {
                            self.report = if self.report == Some(key) { None } else { Some(key) };
                            cx.store.refresh("admin/integrity");
                        }
                    }
                });
            });
            if self.report == Some(key) {
                let path = with_query("admin/integrity/report", &[("type", key), ("limit", "200")]);
                let Some(report) = cx.store.get(&path) else {
                    view::muted(ui, cx.store.error(&path).unwrap_or("Lädt …"));
                    continue;
                };
                let items = report.list("items");
                if items.is_empty() {
                    view::muted(ui, "Nichts gefunden.");
                }
                ScrollArea::vertical().id_salt(key).max_height(220.0).show(ui, |ui| {
                    for item in items {
                        ui.add(
                            egui::Label::new(RichText::new(item.text("path")).monospace().size(12.0))
                                .truncate(),
                        );
                    }
                });
                if report["nextCursor"].is_string() {
                    view::muted(ui, "Es gibt noch mehr; hier stehen die ersten 200.");
                }
            }
        }
        if ui.button("Zahlen neu laden").clicked() {
            cx.store.refresh("admin/integrity");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_cover_every_setting_once() {
        let mut seen = std::collections::HashSet::new();
        for s in groups().iter().flat_map(|g| &g.fields) {
            assert!(!s.title.is_empty() && seen.insert(&s.path), "{}", s.path);
        }
        assert!(seen.len() > 150);
    }

    #[test]
    fn user_form_checks_its_fields() {
        let mut w = UserWindow::new(None);
        (w.email, w.name) = ("a@b.de".into(), "A".into());
        (w.password, w.again) = ("geheim12".into(), "geheim1".into());
        assert!(w.body().is_none());
        w.again = "geheim12".into();
        w.quota = "1,5".into();
        assert_eq!(w.body().unwrap()["quotaSizeInBytes"], 1_610_612_736u64);
        let old = UserWindow::new(Some(&json!({ "id": "x", "email": "a@b.de", "name": "A" })));
        assert!(old.body().unwrap().get("password").is_none());
    }
}
