//! Konto: Passwort, PIN-Code, API-Schlüssel und Funktionen.
//! Geheimes steht nur so lange im Speicher, wie das Feld offen ist.

use std::collections::HashSet;

use eframe::egui::{Align, CollapsingHeader, DragValue, Layout, RichText, ScrollArea, TextEdit, Ui};
use serde_json::{Value, json};

use crate::pages::card;
use crate::store::{Call, Json};
use crate::theme::{self, icon};
use crate::view::{self, Cx, View, buttons, field, secret, switch, title};
use crate::{dates, social};

#[derive(Default)]
pub struct Account {
    pub password: Password,
    pin: Pin,
}

#[derive(Default)]
pub struct Password {
    old: String,
    new: String,
    again: String,
    sign_out: bool,
}

#[derive(Default)]
struct Pin {
    old: String,
    new: String,
    password: String,
}

const MIN_PASSWORD: usize = 8;

fn digits(text: &mut String) -> bool {
    text.retain(|c| c.is_ascii_digit());
    text.truncate(6);
    text.len() == 6
}

impl Account {
    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        card(ui, "Passwort", |ui| {
            let p = &mut self.password;
            secret(ui, "Altes Passwort", &mut p.old);
            secret(ui, "Neues Passwort", &mut p.new);
            secret(ui, "Neues Passwort wiederholen", &mut p.again);
            ui.checkbox(&mut p.sign_out, "Alle anderen Geräte abmelden");
            let c = theme::of(ui);
            if !p.new.is_empty() && p.new.chars().count() < MIN_PASSWORD {
                ui.colored_label(c.warn, "Mindestens 8 Zeichen");
            } else if !p.again.is_empty() && p.new != p.again {
                ui.colored_label(c.danger, "Die Passwörter stimmen nicht überein.");
            }
            let ready = !p.old.is_empty() && p.new.chars().count() >= MIN_PASSWORD && p.new == p.again;
            if ui.add_enabled_ui(ready, |ui| theme::primary_button(ui, "Passwort ändern").clicked()).inner {
                let body =
                    json!({ "password": p.old, "newPassword": p.new, "invalidateSessions": p.sign_out });
                let call =
                    Call::post("auth/change-password", body).what("Passwort").say("Passwort geändert.");
                cx.call(call.then(|app, _| {
                    app.account.password = Password::default();
                    app.backend.load_account();
                }));
            }
        });
        card(ui, "PIN-Code für den gesperrten Ordner", |ui| {
            let p = &mut self.pin;
            secret(ui, "Alter PIN-Code", &mut p.old);
            secret(ui, "Neuer PIN-Code (6 Ziffern)", &mut p.new);
            let ready = digits(&mut p.old) & digits(&mut p.new);
            if ui.add_enabled_ui(ready, |ui| theme::primary_button(ui, "PIN-Code ändern").clicked()).inner {
                let body = json!({ "pinCode": p.old, "newPinCode": p.new });
                let call = Call::put("auth/pin-code", body).what("PIN-Code").say("PIN-Code geändert.");
                cx.call(call.then(|app, _| app.account.pin = Pin::default()));
            }
            CollapsingHeader::new("PIN-Code vergessen?").show(ui, |ui| {
                view::muted(
                    ui,
                    "Mit deinem Passwort löschst du den PIN-Code und legst danach einen neuen an.",
                );
                secret(ui, "Dein Passwort", &mut p.password);
                let ready = !p.password.is_empty();
                if ui.add_enabled_ui(ready, |ui| theme::danger_button(ui, "PIN-Code löschen").clicked()).inner
                {
                    let body = json!({ "password": p.password });
                    let call =
                        Call::delete_with("auth/pin-code", body).what("PIN-Code").say("PIN-Code gelöscht.");
                    cx.call(call.then(|app, _| app.account.pin = Pin::default()));
                }
            });
        });
        card(ui, "Partner", |ui| social::partners(ui, cx));
        card(ui, "API-Schlüssel", |ui| keys(ui, cx));
        card(ui, "Funktionen", |ui| features(ui, cx));
    }
}

fn keys(ui: &mut Ui, cx: &mut Cx) {
    view::muted(ui, "Mit einem API-Schlüssel greifen andere Programme auf dein Konto zu.");
    let Some(list) = cx.store.get("api-keys") else {
        return view::muted(ui, cx.store.error("api-keys").unwrap_or("Lädt …"));
    };
    for key in list.as_array().into_iter().flatten() {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(key.text("name")).font(theme::medium(14.0)));
                let rights = match key.list("permissions") {
                    [all] if all == "all" => "Alle Rechte".to_owned(),
                    list => format!("{} Rechte", list.len()),
                };
                view::muted(ui, format!("{rights} · erstellt {}", dates::short(key.text("createdAt"))));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::icon_button(ui, icon::DELETE, "Schlüssel löschen").clicked() {
                    let call = Call::delete(format!("api-keys/{}", key.text("id"))).refresh("api-keys");
                    let text = "Programme mit diesem Schlüssel verlieren sofort den Zugriff.";
                    cx.confirm(format!("„{}“ löschen?", key.text("name")), text, "Löschen", call);
                }
                if theme::icon_button(ui, icon::PENCIL, "Bearbeiten").clicked() {
                    cx.open(KeyWindow::new(Some(key)));
                }
            });
        });
    }
    if ui.button("+ Neuer API-Schlüssel").clicked() {
        cx.open(KeyWindow::new(None));
    }
}

struct KeyWindow {
    id: Option<String>,
    name: String,
    all: bool,
    rights: HashSet<String>,
}

impl KeyWindow {
    fn new(key: Option<&Value>) -> Self {
        let rights: HashSet<String> = key
            .map(|k| k.list("permissions"))
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        Self {
            id: key.map(|k| k.text("id").to_owned()),
            name: key.map_or("API-Schlüssel", |k| k.text("name")).to_owned(),
            all: rights.contains("all"),
            rights,
        }
    }
}

/// Alle Rechte aus der API-Beschreibung.
const RIGHTS: &str = include_str!("../assets/rechte.txt");

impl View for KeyWindow {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, if self.id.is_some() { "API-Schlüssel bearbeiten" } else { "Neuer API-Schlüssel" });
        field(ui, "Name", &mut self.name);
        switch(ui, &mut self.all, "Alle Rechte", "Besser nur erlauben, was das Programm wirklich braucht.");
        if !self.all {
            ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                for right in RIGHTS.lines().filter(|r| *r != "all") {
                    let mut on = self.rights.contains(right);
                    if ui.checkbox(&mut on, right).changed() {
                        if on {
                            self.rights.insert(right.to_owned());
                        } else {
                            self.rights.remove(right);
                        }
                    }
                }
            });
        }
        let ready = !self.name.trim().is_empty() && (self.all || self.rights.iter().any(|r| r != "all"));
        if buttons(ui, cx, if self.id.is_some() { "Sichern" } else { "Erstellen" }, ready) {
            let mut rights: Vec<&str> =
                self.rights.iter().map(String::as_str).filter(|r| *r != "all").collect();
            rights.sort_unstable();
            if self.all {
                rights = vec!["all"];
            }
            let body = json!({ "name": self.name.trim(), "permissions": rights });
            match &self.id {
                Some(id) => {
                    let call = Call::patch(format!("api-keys/{id}"), body).say("Gesichert.");
                    cx.submit(call.refresh("api-keys"));
                }
                None => cx.submit(Call::post("api-keys", body).refresh("api-keys").then(|app, made| {
                    app.open_window(Box::new(Secret(made.text("secret").to_owned())));
                })),
            }
        }
    }
}

/// Zeigt den neuen Schlüssel ein einziges Mal; er wird nirgends gespeichert.
struct Secret(String);

impl View for Secret {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, "Dein neuer API-Schlüssel");
        ui.label("Er wird nur jetzt angezeigt. Bewahre ihn sicher auf, z. B. in Bitwarden.");
        ui.add_space(6.0);
        let mut text = self.0.as_str();
        ui.add(TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if theme::primary_button(ui, "Kopieren").clicked() {
                cx.copy(ui, self.0.clone());
            }
            if ui.button("Fertig").clicked() {
                cx.close();
            }
        });
    }
}

type Field = (&'static str, &'static str, &'static str);

/// (Gruppe, Name, Erklärung, weitere Schalter)
const FEATURES: [(&str, &str, &str, &[Field]); 8] = [
    ("folders", "Ordner", "Fotos nach Ordnern auf dem Server ansehen", &[SIDEBAR]),
    ("memories", "Erinnerungen", "Fotos vom selben Tag aus früheren Jahren", &[SIDEBAR]),
    ("people", "Personen", "Personen auf Fotos erkennen und ordnen", &[SIDEBAR]),
    ("ratings", "Bewertung mit Sternen", "Sterne in den Informationen zum Foto", &[]),
    ("sharedLinks", "Freigabe-Links", "Fotos mit einem Link teilen", &[SIDEBAR]),
    ("tags", "Tags", "Fotos mit Stichwörtern ordnen", &[SIDEBAR]),
    ("emailNotifications", "E-Mail-Benachrichtigungen", "", &MAILS),
    ("appriseNotifications", "Apprise-Benachrichtigungen", "", &MAILS),
];
const SIDEBAR: Field = ("sidebarWeb", "In der Seitenleiste zeigen", "");
const MAILS: [Field; 2] =
    [("albumInvite", "Einladung in ein Album", ""), ("albumUpdate", "Neues in einem geteilten Album", "")];

fn features(ui: &mut Ui, cx: &mut Cx) {
    const PATH: &str = "users/me/preferences";
    let Some(prefs) = cx.store.get(PATH) else {
        return view::muted(ui, cx.store.error(PATH).unwrap_or("Lädt …"));
    };
    let mut change = None;
    for (group, name, text, more) in FEATURES {
        let now = &prefs[group];
        let mut on = now.flag("enabled");
        if switch(ui, &mut on, name, text) {
            change = Some(json!({ group: { "enabled": on } }));
        }
        if now.flag("enabled") {
            ui.indent(group, |ui| {
                for (key, name, text) in more {
                    let mut on = now.flag(key);
                    if switch(ui, &mut on, name, text) {
                        change = Some(json!({ group: { *key: on } }));
                    }
                }
                if group == "memories" {
                    ui.horizontal(|ui| {
                        ui.label("Sekunden pro Foto");
                        let id = ui.scope_id().with("dauer");
                        let mut n = ui.data(|d| d.get_temp(id)).unwrap_or(now.number("duration"));
                        let drag = ui.add(DragValue::new(&mut n).range(1..=60));
                        ui.data_mut(|d| d.insert_temp(id, n));
                        if drag.drag_stopped() || drag.lost_focus() {
                            change = Some(json!({ group: { "duration": n } }));
                        }
                    });
                }
            });
        }
    }
    let mut on = prefs["recentlyAdded"].flag("sidebarWeb");
    if switch(ui, &mut on, "„Kürzlich hinzugefügt“ in der Seitenleiste", "") {
        change = Some(json!({ "recentlyAdded": { "sidebarWeb": on } }));
    }
    let mut on = prefs["download"].flag("includeEmbeddedVideos");
    if switch(ui, &mut on, "Videos von Live-Fotos mit herunterladen", "") {
        change = Some(json!({ "download": { "includeEmbeddedVideos": on } }));
    }
    ui.horizontal(|ui| {
        ui.label("Reihenfolge in neuen Alben");
        let mut order = prefs["albums"].text("defaultAssetOrder").to_owned();
        let options = [("desc".to_owned(), "Neueste zuerst"), ("asc".to_owned(), "Älteste zuerst")];
        if view::choice(ui, "album-folge", &mut order, &options) {
            change = Some(json!({ "albums": { "defaultAssetOrder": order } }));
        }
    });
    if let Some(change) = change {
        // Die Seitenleiste richtet sich danach, deshalb gleich abgleichen.
        cx.call(Call::patch(PATH, change).refresh(PATH).then(|app, _| app.backend.sync_soon()));
    }
}
