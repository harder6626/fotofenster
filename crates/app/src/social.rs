//! Teilen: Album-Optionen, Freigabe-Links, Kommentare und Partner.

use eframe::egui::{self, Align, Key as Kbd, Layout, RichText, ScrollArea, Sense, TextEdit, Ui, Vec2, vec2};
use immich_api::types::User;
use immich_api::with_query;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::pages;
use crate::store::{Call, Json};
use crate::theme::{self, icon};
use crate::view::{self, Cx, View, buttons, field, secret, switch, title, toggle};
use crate::{dates, images::Images};

fn user(value: &Value) -> Option<User> {
    serde_json::from_value(value.clone()).ok()
}

/// Bild, Name und E-Mail in einer Zeile.
pub fn person_row(ui: &mut Ui, images: &mut Images, user: &User) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
    theme::avatar(ui, images, user, rect);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.label(RichText::new(user.label()).font(theme::medium(14.0)));
        view::muted(ui, user.email.as_str());
    });
}

const ROLES: [(&str, &str); 2] = [("editor", "Bearbeiten"), ("viewer", "Ansehen")];

/// Name, Beschreibung, Kommentare und Freigaben eines Albums.
pub struct AlbumOptions {
    id: Uuid,
    text: Option<(String, String)>,
}

impl AlbumOptions {
    pub fn new(id: Uuid) -> Self {
        Self { id, text: None }
    }
}

impl View for AlbumOptions {
    fn width(&self) -> f32 {
        520.0
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, "Album-Optionen");
        let path = format!("albums/{}", self.id);
        let Some(album) = cx.store.get(&path) else {
            view::waiting(ui, cx, &path);
            return;
        };
        let now = (album.text("albumName").to_owned(), album.text("description").to_owned());
        let change = |cx: &mut Cx, body: Value| {
            let call = Call::patch(format!("albums/{}", album.text("id")), body);
            cx.call(call.refresh("albums").then(|app, _| app.backend.load_albums()));
        };
        let height = ui.ctx().content_rect().height() - 220.0;
        ScrollArea::vertical().max_height(height).show(ui, |ui| {
            let (name, about) = self.text.get_or_insert_with(|| now.clone());
            field(ui, "Name", name);
            view::lines(ui, "Beschreibung", about, "");
            let edited =
                (name.trim(), about.trim()) != (now.0.as_str(), now.1.as_str()) && !name.trim().is_empty();
            if edited && theme::primary_button(ui, "Name und Beschreibung sichern").clicked() {
                change(cx, json!({ "albumName": name.trim(), "description": view::or_null(about) }));
            }
            ui.add_space(6.0);
            let mut on = album.flag("isActivityEnabled");
            if switch(ui, &mut on, "Kommentare und Likes", "Wer das Album sieht, darf Fotos kommentieren.") {
                change(cx, json!({ "isActivityEnabled": on }));
            }
            ui.horizontal(|ui| {
                ui.label("Reihenfolge");
                let mut order = album.text("order").to_owned();
                let options = [("desc".to_owned(), "Neueste zuerst"), ("asc".to_owned(), "Älteste zuerst")];
                if view::choice(ui, "reihenfolge", &mut order, &options) {
                    change(cx, json!({ "order": order }));
                }
            });
            ui.add_space(10.0);
            ui.label(RichText::new("Personen").font(theme::medium(15.0)));
            let members = album.list("albumUsers");
            for member in members {
                let Some(user) = user(&member["user"]) else { continue };
                ui.horizontal(|ui| {
                    person_row(ui, cx.images, &user);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let role = member.text("role");
                        if role == "owner" {
                            view::muted(ui, "Besitzer");
                            return;
                        }
                        let path = format!("albums/{}/user/{}", self.id, user.id);
                        if theme::icon_button(ui, icon::CLOSE, "Aus Album entfernen").clicked() {
                            let call = Call::delete(path.clone()).refresh("albums");
                            let text = format!("{} sieht das Album dann nicht mehr.", user.label());
                            let call = call.then(|app, _| app.backend.load_albums());
                            cx.confirm("Freigabe beenden?", text, "Entfernen", call);
                        }
                        let mut role = role.to_owned();
                        let options = ROLES.map(|r| (r.0.to_owned(), r.1));
                        if view::choice(ui, ("rolle", user.id), &mut role, &options) {
                            cx.call(Call::put(path, json!({ "role": role })).refresh("albums"));
                        }
                    });
                });
            }
            ui.add_space(6.0);
            if let Some(users) = cx.store.get("users") {
                let inside = |id: &str| members.iter().any(|m| m["user"]["id"] == id);
                let others: Vec<User> = users
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|u| !inside(u.text("id")))
                    .filter_map(user)
                    .collect();
                if others.is_empty() {
                    view::muted(ui, "Alle Personen auf diesem Server sehen das Album schon.");
                } else {
                    ui.menu_button("+ Person einladen", |ui| {
                        for user in &others {
                            if ui.button(user.label()).clicked() {
                                let list = json!([{ "userId": user.id, "role": "editor" }]);
                                let call = Call::put(
                                    format!("albums/{}/users", self.id),
                                    json!({ "albumUsers": list }),
                                );
                                let call =
                                    call.say(format!("{} eingeladen.", user.label())).refresh("albums");
                                cx.call(call.then(|app, _| app.backend.load_albums()));
                                ui.close();
                            }
                        }
                    });
                }
            }
            ui.add_space(12.0);
            ui.label(RichText::new("Freigabe-Links").font(theme::medium(15.0)));
            let links = with_query("shared-links", &[("albumId", &self.id.to_string())]);
            if let Some(list) = cx.store.get(&links) {
                for link in list.as_array().into_iter().flatten() {
                    link_row(ui, cx, link);
                }
            }
            if ui.button("+ Link erstellen").clicked() {
                cx.open(LinkWindow::album(self.id));
            }
        });
        ui.add_space(12.0);
        if ui.button("Fertig").clicked() {
            cx.close();
        }
    }
}

/// Öffentliche Adresse eines Links.
pub fn link_url(server: &str, link: &Value) -> String {
    let server = server.trim().trim_end_matches('/');
    let server = server.strip_suffix("/api").unwrap_or(server);
    let start = if server.contains("://") { "" } else { "https://" };
    match link.text("slug") {
        "" => format!("{start}{server}/share/{}", link.text("key")),
        slug => format!("{start}{server}/s/{}", immich_api::segment(slug)),
    }
}

fn expiry(link: &Value) -> String {
    let Some(end) = dates::parse(link.text("expiresAt")) else { return "Läuft nie ab".into() };
    if end < dates::now() {
        return "Abgelaufen".into();
    }
    format!("Läuft ab: {}", dates::short(link.text("expiresAt")))
}

fn link_row(ui: &mut Ui, cx: &mut Cx, link: &Value) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let album = link["album"].text("albumName");
            let name = match (link.text("description"), album) {
                ("", "") => pages::entries(link.list("assets").len()),
                ("", album) => format!("Album „{album}“"),
                (text, _) => text.to_owned(),
            };
            ui.label(RichText::new(name).font(theme::medium(14.0)));
            let mut facts = vec![expiry(link)];
            for (on, text) in [
                (!link.text("password").is_empty(), "Passwort"),
                (link.flag("allowUpload"), "Hochladen erlaubt"),
                (link.flag("allowDownload"), "Herunterladen erlaubt"),
            ] {
                if on {
                    facts.push(text.into());
                }
            }
            view::muted(ui, facts.join(" · "));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::icon_button(ui, icon::DELETE, "Link löschen").clicked() {
                let call = Call::delete(format!("shared-links/{}", link.text("id"))).refresh("shared-links");
                cx.confirm(
                    "Link löschen?",
                    "Wer den Link hat, sieht danach nichts mehr.",
                    "Link löschen",
                    call,
                );
            }
            if theme::icon_button(ui, icon::PENCIL, "Link bearbeiten").clicked() {
                cx.open(LinkWindow::edit(link));
            }
            if theme::icon_button(ui, icon::COPY, "Link kopieren").clicked() {
                let url = link_url(cx.server, link);
                cx.copy(ui, url);
            }
        });
    });
    ui.add_space(4.0);
}

enum Target {
    Album(Uuid),
    Photos(Vec<Uuid>),
    /// Vorhandener Link; `true` = hat ein Passwort.
    Existing(String, bool),
}

pub struct LinkWindow {
    target: Target,
    description: String,
    password: String,
    clear_password: bool,
    slug: String,
    upload: bool,
    download: bool,
    metadata: bool,
    /// Sekunden ab jetzt; 0 = nie, -1 = unverändert
    expires: i64,
    done: Option<Value>,
}

const DAY: i64 = 86_400;

impl LinkWindow {
    fn new(target: Target) -> Self {
        Self {
            target,
            description: String::new(),
            password: String::new(),
            clear_password: false,
            slug: String::new(),
            upload: false,
            download: true,
            metadata: true,
            expires: 0,
            done: None,
        }
    }

    pub fn album(id: Uuid) -> Self {
        Self::new(Target::Album(id))
    }

    pub fn photos(ids: Vec<Uuid>) -> Self {
        Self::new(Target::Photos(ids))
    }

    fn edit(link: &Value) -> Self {
        let id = link.text("id").to_owned();
        Self {
            description: link.text("description").into(),
            slug: link.text("slug").into(),
            upload: link.flag("allowUpload"),
            download: link.flag("allowDownload"),
            metadata: link.flag("showMetadata"),
            expires: -1,
            ..Self::new(Target::Existing(id, !link.text("password").is_empty()))
        }
    }

    fn call(&self) -> Call {
        let mut body = json!({
            "description": view::or_null(&self.description), "slug": view::or_null(&self.slug),
            "allowUpload": self.upload, "allowDownload": self.download && self.metadata,
            "showMetadata": self.metadata,
        });
        if !self.password.is_empty() {
            body["password"] = json!(self.password);
        } else if self.clear_password {
            body["password"] = Value::Null;
        }
        match self.expires {
            -1 => {}
            0 => body["expiresAt"] = Value::Null,
            n => body["expiresAt"] = json!(dates::iso_utc(dates::now() + n)),
        }
        match &self.target {
            Target::Existing(id, _) => return Call::patch(format!("shared-links/{id}"), body),
            Target::Album(id) => {
                body["type"] = json!("ALBUM");
                body["albumId"] = json!(id);
            }
            Target::Photos(ids) => {
                body["type"] = json!("INDIVIDUAL");
                body["assetIds"] = json!(ids);
            }
        }
        Call::post("shared-links", body)
    }
}

impl View for LinkWindow {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if let Some(link) = &self.done {
            title(ui, "Link ist fertig");
            let mut url = link_url(cx.server, link);
            ui.add(TextEdit::singleline(&mut url).desired_width(f32::INFINITY));
            view::muted(ui, "Wer diesen Link hat, kann die Fotos ohne Konto ansehen.");
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if theme::primary_button(ui, "Link kopieren").clicked() {
                    cx.copy(ui, url.clone());
                }
                if ui.button("Fertig").clicked() {
                    cx.close();
                }
            });
            return;
        }
        let existing = matches!(self.target, Target::Existing(..));
        title(ui, if existing { "Link bearbeiten" } else { "Link zum Teilen erstellen" });
        field(ui, "Beschreibung", &mut self.description);
        secret(
            ui,
            if existing { "Neues Passwort (leer = unverändert)" } else { "Passwort (freiwillig)" },
            &mut self.password,
        );
        if let Target::Existing(_, true) = self.target {
            ui.checkbox(&mut self.clear_password, "Passwort entfernen");
        }
        field(ui, "Eigene Adresse (freiwillig)", &mut self.slug);
        ui.horizontal(|ui| {
            ui.label("Läuft ab");
            let mut options = vec![
                (0, "Nie"),
                (1800, "Nach 30 Minuten"),
                (3600, "Nach 1 Stunde"),
                (DAY, "Nach 1 Tag"),
                (7 * DAY, "Nach 7 Tagen"),
                (30 * DAY, "Nach 30 Tagen"),
                (90 * DAY, "Nach 3 Monaten"),
                (365 * DAY, "Nach 1 Jahr"),
            ];
            if existing {
                options.insert(0, (-1, "Unverändert"));
            }
            view::choice(ui, "ablauf", &mut self.expires, &options);
        });
        ui.add_space(6.0);
        switch(ui, &mut self.metadata, "Angaben zum Foto zeigen", "Datum, Ort und Kamera");
        ui.add_enabled_ui(self.metadata, |ui| {
            switch(ui, &mut self.download, "Herunterladen erlauben", "");
        });
        switch(ui, &mut self.upload, "Hochladen erlauben", "");
        if buttons(ui, cx, if existing { "Sichern" } else { "Erstellen" }, true) {
            let call = self.call().what("Link").refresh("shared-links");
            if existing {
                cx.submit(call.say("Link gesichert."));
            } else {
                cx.submit(call.then(|app, link| {
                    app.shown().clear_selection();
                    let made = Self { done: Some(link.clone()), ..Self::new(Target::Photos(Vec::new())) };
                    app.open_window(Box::new(made));
                }));
            }
        }
    }
}

#[derive(Default)]
pub struct Links;

impl View for Links {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some(list) = cx.store.get("shared-links") else { return view::waiting(ui, cx, "shared-links") };
        let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
        if list.is_empty() {
            return pages::hint(
                ui,
                "Noch keine Links. Wähle Fotos aus oder öffne ein Album und drücke Teilen.",
            );
        }
        pages::centered(ui, 760.0, |ui| {
            for link in list {
                link_row(ui, cx, link);
                ui.separator();
            }
        });
    }
}

/// Kommentare und Likes zu einem Album oder einem Foto darin.
#[derive(Default)]
pub struct Activity {
    text: String,
    /// Nur neu Geladenes springt ans Ende.
    seen: usize,
}

impl Activity {
    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx, album: Uuid, asset: Option<Uuid>) {
        let album_id = album.to_string();
        let asset_id = asset.map(|a| a.to_string());
        let mut query = vec![("albumId", album_id.as_str())];
        if let Some(asset) = &asset_id {
            query.push(("assetId", asset));
        }
        let path = with_query("activities", &query);
        let me = cx.data.me.as_ref().map(|m| m.id.to_string()).unwrap_or_default();
        let owner = cx.data.albums.iter().flatten().find(|a| a.id == album).and_then(|a| a.owner());
        let mine = owner.is_some_and(|o| o.id.to_string() == me);
        ui.add_space(10.0);
        ui.label(RichText::new("Aktivität").font(theme::medium(18.0)));
        let every = std::time::Duration::from_secs(10);
        let Some(list) = cx.store.live(&path, every) else { return view::waiting(ui, cx, &path) };
        let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
        let body = |kind: &str, comment: Option<&str>| {
            let mut body = json!({ "albumId": album, "type": kind });
            if let Some(asset) = asset {
                body["assetId"] = json!(asset);
            }
            if let Some(text) = comment {
                body["comment"] = json!(text);
            }
            body
        };
        ui.horizontal(|ui| {
            let like = |a: &&Value| a.text("type") == "like" && (asset.is_some() || a["assetId"].is_null());
            let likes = list.iter().filter(like).count();
            let own = list.iter().filter(like).find(|a| a["user"]["id"] == me.as_str());
            let c = theme::of(ui);
            let (sign, color) = if own.is_some() { (icon::LIKE_ON, c.primary) } else { (icon::LIKE, c.fg) };
            if theme::icon_button_colored(ui, sign, "Gefällt mir", color).clicked() {
                let call = match own {
                    Some(own) => Call::delete(format!("activities/{}", own.text("id"))),
                    None => Call::post("activities", body("like", None)),
                };
                cx.call(call.refresh("activities"));
            }
            ui.label(format!("{likes}"));
        });
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let width = ui.available_width() - 52.0;
                let field =
                    ui.add(TextEdit::singleline(&mut self.text).hint_text("Kommentar").desired_width(width));
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Kbd::Enter));
                let send = theme::icon_button(ui, icon::SEND, "Senden").clicked() || enter;
                let text = self.text.trim();
                if send && !text.is_empty() {
                    cx.call(
                        Call::post("activities", body("comment", Some(text)))
                            .what("Kommentar")
                            .refresh("activities"),
                    );
                    self.text.clear();
                }
            });
            ui.add_space(6.0);
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    for entry in list {
                        let Some(user) = user(&entry["user"]) else { continue };
                        ui.horizontal_top(|ui| {
                            let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                            theme::avatar(ui, cx.images, &user, rect);
                            let space = ui.available_width();
                            ui.allocate_ui_with_layout(
                                vec2(space - 46.0, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    let text = match entry.text("type") {
                                        "like" => "gefällt das",
                                        _ => entry.text("comment"),
                                    };
                                    ui.label(RichText::new(user.label()).font(theme::medium(13.0)));
                                    ui.add(egui::Label::new(text).wrap());
                                    view::muted(ui, dates::short(entry.text("createdAt")));
                                },
                            );
                            let own = entry["user"]["id"] == me.as_str() || mine;
                            if own && theme::icon_button(ui, icon::CLOSE, "Löschen").clicked() {
                                let call = Call::delete(format!("activities/{}", entry.text("id")));
                                cx.call(call.refresh("activities"));
                            }
                        });
                        ui.add_space(6.0);
                    }
                    if list.len() > self.seen {
                        ui.scroll_to_cursor(Some(Align::Max));
                    }
                    self.seen = list.len();
                });
            });
        });
    }
}

/// Partner sehen die ganze Fotosammlung; Karte in den Kontoeinstellungen.
pub fn partners(ui: &mut Ui, cx: &mut Cx) {
    let by = with_query("partners", &[("direction", "shared-by")]);
    let with = with_query("partners", &[("direction", "shared-with")]);
    view::muted(ui, "Ein Partner sieht alle deine Fotos, außer Archiv, gesperrtem Ordner und Papierkorb.");
    let mine = cx.store.get(&by);
    for value in mine.as_deref().and_then(Value::as_array).into_iter().flatten() {
        let Some(user) = user(value) else { continue };
        ui.horizontal(|ui| {
            person_row(ui, cx.images, &user);
            view::muted(ui, "sieht deine Fotos");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::icon_button(ui, icon::CLOSE, "Nicht mehr teilen").clicked() {
                    let call = Call::delete(format!("partners/{}", user.id)).refresh("partners");
                    let text = format!("{} sieht deine Fotos dann nicht mehr.", user.label());
                    cx.confirm("Nicht mehr teilen?", text, "Nicht mehr teilen", call);
                }
            });
        });
    }
    let others = cx.store.get(&with);
    for value in others.as_deref().and_then(Value::as_array).into_iter().flatten() {
        let Some(user) = user(value) else { continue };
        ui.horizontal(|ui| {
            person_row(ui, cx.images, &user);
            view::muted(ui, "teilt Fotos mit dir");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut on = value.flag("inTimeline");
                if toggle(ui, &mut on, "In meinen Fotos zeigen") {
                    let call = Call::put(format!("partners/{}", user.id), json!({ "inTimeline": on }));
                    cx.call(call.refresh("partners").then(|app, _| app.photos_changed()));
                }
                view::muted(ui, "In meinen Fotos zeigen");
            });
        });
    }
    if let (Some(users), Some(mine)) = (cx.store.get("users"), mine) {
        let me = cx.data.me.as_ref().map(|m| m.id);
        let known = |id: &Value| mine.as_array().is_some_and(|l| l.iter().any(|p| &p["id"] == id));
        let free: Vec<User> = users
            .as_array()
            .into_iter()
            .flatten()
            .filter(|u| !known(&u["id"]))
            .filter_map(user)
            .filter(|u| Some(u.id) != me)
            .collect();
        if !free.is_empty() {
            ui.menu_button("+ Partner hinzufügen", |ui| {
                for user in &free {
                    if ui.button(user.label()).clicked() {
                        let call =
                            Call::post("partners", json!({ "sharedWithId": user.id })).refresh("partners");
                        let text = format!("{} sieht danach alle deine Fotos.", user.label());
                        cx.confirm("Fotos mit Partner teilen?", text, "Teilen", call);
                        ui.close();
                    }
                }
            });
        }
    }
}

/// Fläche der Aktivitäts-Leiste, damit das Foto daneben Platz hat.
pub const PANEL: f32 = 320.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses() {
        let plain = json!({ "key": "abc", "slug": null });
        assert_eq!(link_url("https://foto.example.org/", &plain), "https://foto.example.org/share/abc");
        let named = json!({ "key": "abc", "slug": "urlaub 26" });
        assert_eq!(link_url("foto.example.org/api", &named), "https://foto.example.org/s/urlaub%2026");
    }
}
