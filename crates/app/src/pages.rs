//! Seiten der Seitenleiste, die keine Zeitleiste sind.

use eframe::egui::{
    self, Align, Align2, Button, Color32, CornerRadius, CursorIcon, FontId, Frame, Id, Image, Key as Kbd,
    Layout, Rect, RichText, Role, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use immich_api::types::{
    Album, Counts, ExploreField, LockStatus, Notification, Person, Preferences, Queue, Search, ServerStats,
    Session, User,
};
use uuid::Uuid;

use crate::account::Account;
use crate::backend::Live;
use crate::config::Config;
use crate::dates;
use crate::images::{Images, Key, Kind};
use crate::people;
use crate::shell::Page;
use crate::store::Call;
use crate::theme::{self, icon};
use crate::view::{self, Cx};

/// Alles, was vom Server geladen wurde und mehrere Seiten brauchen.
#[derive(Default)]
pub struct Data {
    pub me: Option<User>,
    pub prefs: Preferences,
    pub live: Live,
    pub people: Option<Vec<Person>>,
    pub albums: Option<Vec<Album>>,
    pub partners: Vec<User>,
    pub explore: Option<Vec<ExploreField>>,
    pub lock: Option<LockStatus>,
    pub notifications: Vec<Notification>,
    pub account: Option<(Counts, Vec<Session>)>,
    pub admin: Option<(ServerStats, Vec<Queue>)>,
}

pub enum Action {
    Go(Page),
    Search(Search),
    OpenPerson(Uuid),
    OpenAlbum(Uuid),
    OpenPartner(User),
    NewAlbum,
    Unlock {
        pin: String,
        create: bool,
    },
    Rename(String),
    Picture,
    EndSession(Uuid),
    Dark(Option<bool>),
    CacheSize(u32),
    /// Ordner zum Überwachen auswählen oder damit aufhören.
    Watch(bool),
    Autostart(bool),
    PauseQueue(String, bool),
}

fn section(ui: &mut Ui, title: &str, more: bool) -> bool {
    let mut clicked = false;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).font(theme::medium(16.0)));
        if more {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let text = RichText::new("Alles anzeigen").font(theme::medium(13.5));
                clicked = ui.add(Button::new(text).frame(false)).clicked();
            });
        }
    });
    ui.add_space(8.0);
    clicked
}

pub fn hint(ui: &mut Ui, text: &str) {
    let color = theme::of(ui).muted;
    ui.vertical_centered(|ui| {
        ui.add_space(60.0);
        ui.label(RichText::new(text).size(15.0).color(color));
    });
}

/// Quadratisches Bild mit runden Ecken.
fn cover(ui: &Ui, images: &mut Images, key: Option<Key>, rect: Rect, round: u8) {
    let texture = key.and_then(|k| images.get(k).map(|t| (k, t)));
    match texture {
        Some((k, t)) => {
            let uv = crate::places::square(images.resolution(k));
            Image::new((t, rect.size())).uv(uv).corner_radius(CornerRadius::same(round)).paint_at(ui, rect);
        }
        None => {
            let c = theme::of(ui);
            ui.painter().rect_filled(rect, CornerRadius::same(round), c.card);
            if key.is_none() {
                theme::paint_icon(ui.painter(), rect.center(), icon::ALBUM, 48.0, c.border);
            }
        }
    }
}

pub fn explore(ui: &mut Ui, images: &mut Images, data: &Data) -> Option<Action> {
    let mut out = None;
    let items = |name: &str| {
        let fields = data.explore.iter().flatten();
        fields.filter(|f| f.field_name == name).flat_map(|f| &f.items).collect::<Vec<_>>()
    };
    let (cities, recent) = (items("exifInfo.city"), items("createdAt"));
    let shown: Vec<&Person> = data.people.iter().flatten().filter(|p| !p.is_hidden).collect();
    if data.explore.is_none() && data.people.is_none() {
        hint(ui, "Lädt …");
        return None;
    }
    if shown.is_empty() && cities.is_empty() && recent.is_empty() {
        hint(ui, "Lade weitere Fotos hoch, um deine Sammlung zu erkunden.");
        return None;
    }
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let width = ui.available_width();
        if !shown.is_empty() {
            if section(ui, "Personen", true) {
                out = Some(Action::Go(Page::People));
            }
            let fit = ((width + 16.0) / 128.0) as usize;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                for person in shown.iter().take(fit) {
                    let (rect, response) = ui.allocate_exact_size(vec2(112.0, 142.0), Sense::click());
                    let face = Rect::from_min_size(rect.min, Vec2::splat(112.0));
                    people::portrait(ui, images, person, face);
                    if response.hovered() {
                        let stroke = Stroke::new(2.0, theme::of(ui).primary);
                        ui.painter().circle_stroke(face.center(), 57.0, stroke);
                    }
                    let name = people::name_of(person).unwrap_or_default();
                    label_below(ui, rect, name);
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        out = Some(Action::OpenPerson(person.id));
                    }
                }
            });
            ui.add_space(16.0);
        }
        if !cities.is_empty() {
            if section(ui, "Orte", true) {
                out = Some(Action::Go(Page::Map));
            }
            let fit = ((width + 16.0) / 160.0) as usize;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                for item in cities.iter().take(fit) {
                    let (rect, response) = ui.allocate_exact_size(Vec2::splat(144.0), Sense::click());
                    let photo = crate::sync::photo_from(&item.data);
                    cover(ui, images, Some(Key::new(&photo, Kind::Thumb)), rect, 12);
                    ui.painter().rect_filled(rect, 12.0, Color32::from_black_alpha(70));
                    let at = rect.center_bottom() - vec2(0.0, 12.0);
                    let font = theme::medium(14.0);
                    ui.painter().text(at, Align2::CENTER_BOTTOM, &item.value, font, Color32::WHITE);
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        out = Some(Action::Search(Search::City(item.value.clone())));
                    }
                }
            });
            ui.add_space(16.0);
        }
        if !recent.is_empty() {
            let mut open = section(ui, "Kürzlich hinzugefügt", true);
            let mut left = width;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for item in &recent {
                    let photo = crate::sync::photo_from(&item.data);
                    let size = vec2(168.0 * photo.ratio.min(2.0), 168.0);
                    left -= size.x + 4.0;
                    if left < 0.0 {
                        break;
                    }
                    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                    let key = Key::new(&photo, Kind::Thumb);
                    match images.get(key) {
                        Some(t) => Image::new((t, size)).corner_radius(12).paint_at(ui, rect),
                        None => cover(ui, images, Some(key), rect, 12),
                    }
                    open |= response.on_hover_cursor(CursorIcon::PointingHand).clicked();
                }
            });
            if open {
                out = Some(Action::Go(Page::Recent));
            }
        }
    });
    out
}

/// `1 Eintrag`, `1.234 Einträge`
pub fn entries(n: usize) -> String {
    format!("{} {}", crate::thousands(n as u32), if n == 1 { "Eintrag" } else { "Einträge" })
}

fn label_below(ui: &Ui, rect: Rect, text: &str) {
    let color = theme::of(ui).fg;
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), theme::medium(13.5), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = ui.painter().layout_job(job);
    let pos = pos2(rect.center().x - galley.size().x / 2.0, rect.bottom() - galley.size().y);
    ui.painter().galley(pos, galley, color);
}

const ALBUM: Vec2 = vec2(224.0, 290.0);

/// Alben als Kacheln; gibt das angeklickte zurück.
fn album_grid(ui: &mut Ui, images: &mut Images, albums: &[&Album], me: Option<Uuid>) -> Option<Uuid> {
    let mut out = None;
    let columns = ((ui.available_width() / ALBUM.x) as usize).max(1);
    let rows = albums.len().div_ceil(columns);
    ScrollArea::vertical().auto_shrink(false).show_rows(ui, ALBUM.y, rows, |ui, range| {
        for row in range {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for album in albums.iter().skip(row * columns).take(columns) {
                    let (rect, response) = ui.allocate_exact_size(ALBUM, Sense::click());
                    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &album.album_name));
                    let c = theme::of(ui);
                    let hover = response.hovered() || response.has_focus();
                    if hover {
                        ui.painter().rect_filled(rect.shrink(4.0), 16.0, c.card);
                    }
                    let inner = rect.shrink(16.0);
                    let image = Rect::from_min_size(inner.min, Vec2::splat(inner.width()));
                    cover(ui, images, album.album_thumbnail_asset_id.map(Key::cover), image, 16);
                    let color = if hover { c.primary } else { c.fg };
                    let font = theme::medium(16.0);
                    let mut job = egui::text::LayoutJob::simple(album.album_name.clone(), font, color, 192.0);
                    job.wrap.max_rows = 1;
                    let name = ui.painter().layout_job(job);
                    let below = image.left_bottom() + vec2(0.0, 12.0);
                    let height = name.size().y;
                    ui.painter().galley(below, name, color);
                    let count = album.asset_count;
                    let mut text = entries(count as usize);
                    if album.shared {
                        text += match album.owner() {
                            Some(owner) if Some(owner.id) != me => " • Mit dir geteilt",
                            _ => " • Geteilt",
                        };
                    }
                    let at = below + vec2(0.0, height + 3.0);
                    ui.painter().text(at, Align2::LEFT_TOP, text, FontId::proportional(13.0), c.muted);
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        out = Some(album.id);
                    }
                }
            });
        }
    });
    out
}

pub fn albums(ui: &mut Ui, images: &mut Images, data: &Data, search: &mut String) -> Option<Action> {
    let Some(albums) = &data.albums else {
        hint(ui, "Lädt …");
        return None;
    };
    if albums.is_empty() {
        hint(ui, "Erstelle ein Album, um deine Fotos und Videos zu organisieren");
        return None;
    }
    ui.add(TextEdit::singleline(search).hint_text("Alben durchsuchen").desired_width(280.0));
    ui.add_space(8.0);
    let text = search.trim().to_lowercase();
    let mut list: Vec<&Album> =
        albums.iter().filter(|a| a.album_name.to_lowercase().contains(&text)).collect();
    // Wie im Web: Album mit dem neuesten Foto zuerst.
    list.sort_by(|a, b| b.end_date.cmp(&a.end_date).then_with(|| a.album_name.cmp(&b.album_name)));
    if list.is_empty() {
        hint(ui, "Kein Album gefunden.");
    }
    album_grid(ui, images, &list, data.me.as_ref().map(|m| m.id)).map(Action::OpenAlbum)
}

pub fn sharing(ui: &mut Ui, images: &mut Images, data: &Data) -> Option<Action> {
    let mut out = None;
    if !data.partners.is_empty() {
        section(ui, "Partner", false);
        ui.horizontal_wrapped(|ui| {
            for partner in &data.partners {
                let (rect, response) = ui.allocate_exact_size(vec2(280.0, 76.0), Sense::click());
                let c = theme::of(ui);
                if response.hovered() {
                    ui.painter().rect_filled(rect, 10.0, c.hover);
                }
                let face = Rect::from_center_size(rect.left_center() + vec2(42.0, 0.0), Vec2::splat(48.0));
                theme::avatar(ui, images, partner, face);
                let at = rect.left_center() + vec2(80.0, -2.0);
                ui.painter().text(at, Align2::LEFT_BOTTOM, partner.label(), theme::medium(15.0), c.fg);
                let font = FontId::proportional(13.0);
                ui.painter().text(at + vec2(0.0, 4.0), Align2::LEFT_TOP, &partner.email, font, c.muted);
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    out = Some(Action::OpenPartner(partner.clone()));
                }
            }
        });
        ui.separator();
    }
    section(ui, "Alben", false);
    let shared: Vec<&Album> = data.albums.iter().flatten().filter(|a| a.shared).collect();
    if shared.is_empty() {
        let text = "Erstelle ein Album, um Fotos und Videos mit Personen in deinem Netzwerk zu teilen";
        hint(ui, if data.albums.is_some() { text } else { "Lädt …" });
        return out;
    }
    album_grid(ui, images, &shared, data.me.as_ref().map(|m| m.id)).map(Action::OpenAlbum).or(out)
}

/// Kasten mit Überschrift.
pub fn card(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let c = theme::of(ui);
    let frame = Frame::new().stroke(Stroke::new(1.0, c.border)).corner_radius(24).inner_margin(20);
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).font(theme::medium(15.0)).color(c.primary));
        ui.add_space(6.0);
        add(ui);
    });
    ui.add_space(14.0);
}

pub fn centered(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let space = ((ui.available_width() - width) / 2.0).max(0.0);
        let width = width.min(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(space);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                ui.set_width(width);
                ui.add_space(14.0);
                add(ui);
            });
        });
    });
}

/// Zeile mit Symbol, die zu einer anderen Seite führt.
fn link(ui: &mut Ui, sign: char, text: &str) -> bool {
    let c = theme::of(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    if response.hovered() {
        ui.painter().rect_filled(rect, 10.0, c.hover);
    }
    theme::paint_icon(ui.painter(), rect.left_center() + vec2(22.0, 0.0), sign, 24.0, c.primary);
    let font = FontId::proportional(15.0);
    ui.painter().text(rect.left_center() + vec2(50.0, 0.0), Align2::LEFT_CENTER, text, font, c.fg);
    theme::paint_icon(ui.painter(), rect.right_center() - vec2(20.0, 0.0), icon::RIGHT, 20.0, c.muted);
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

pub fn utilities(ui: &mut Ui) -> Option<Action> {
    let mut out = None;
    centered(ui, 576.0, |ui| {
        card(ui, "Organisiere deine Bibliothek", |ui| {
            if link(ui, icon::LARGE, "Große Dateien überprüfen") {
                out = Some(Action::Search(Search::Large));
            }
            for (sign, text, page) in [
                (icon::DUPLICATES, "Duplikate überprüfen", Page::Duplicates),
                (icon::GPS, "Standorte verwalten", Page::Geo),
                (icon::WORKFLOWS, "Workflows", Page::Workflows),
            ] {
                if link(ui, sign, text) {
                    out = Some(Action::Go(page));
                }
            }
        });
        card(ui, "Weitere Ansichten", |ui| {
            for (sign, page) in [
                (icon::TAG, Page::Tags),
                (icon::FOLDER, Page::Folders),
                (icon::MEMORIES, Page::Memories),
                (icon::LINK, Page::Links),
                (icon::PHOTOS, Page::Recent),
            ] {
                if link(ui, sign, page.title()) {
                    out = Some(Action::Go(page));
                }
            }
        });
    });
    out
}

/// PIN-Abfrage für den gesperrten Ordner. Die PIN wird nirgends gespeichert.
#[derive(Default)]
pub struct Pin {
    first: String,
    second: String,
    asked: bool,
}

impl Pin {
    pub fn show(&mut self, ui: &mut Ui, lock: Option<&LockStatus>) -> Option<Action> {
        let Some(lock) = lock else {
            hint(ui, "Lädt …");
            return None;
        };
        let create = !lock.pin_code;
        let mut out = None;
        ui.vertical_centered(|ui| {
            ui.add_space(80.0);
            let c = theme::of(ui);
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
            theme::paint_icon(ui.painter(), rect.center(), icon::LOCK, 56.0, c.primary);
            ui.add_space(12.0);
            let (title, text) = if create {
                (
                    "PIN-Code festlegen",
                    "Dies ist dein erster Zugriff auf den gesperrten Ordner. Erstelle einen PIN-Code.",
                )
            } else {
                ("PIN-Code eingeben", "Gib deinen PIN-Code ein, um auf den gesperrten Ordner zuzugreifen")
            };
            ui.label(RichText::new(title).font(theme::medium(20.0)));
            ui.label(RichText::new(text).color(c.muted));
            ui.add_space(14.0);
            let field = |ui: &mut Ui, pin: &mut String, hint: &str| {
                let edit = TextEdit::singleline(pin)
                    .password(true)
                    .hint_text(hint)
                    .char_limit(6)
                    .font(FontId::proportional(22.0))
                    .align(Align2::CENTER_CENTER)
                    .desired_width(200.0);
                let response = ui.add(edit);
                pin.retain(|ch| ch.is_ascii_digit());
                response
            };
            let first = field(ui, &mut self.first, "6 Ziffern");
            if !self.asked {
                first.request_focus();
                self.asked = true;
            }
            if create {
                ui.add_space(6.0);
                field(ui, &mut self.second, "Wiederholen");
            }
            let ready = self.first.len() == 6 && (!create || self.first == self.second);
            ui.add_space(12.0);
            let clicked =
                ui.add_enabled_ui(ready, |ui| theme::primary_button(ui, "Entsperren").clicked()).inner;
            if ready && (clicked || ui.input(|i| i.key_pressed(Kbd::Enter))) {
                out = Some(Action::Unlock { pin: std::mem::take(&mut self.first), create });
                *self = Self::default();
            }
        });
        out
    }
}

#[derive(Default)]
pub struct Settings {
    name: Option<String>,
}

impl Settings {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx,
        account: &mut Account,
        config: &Config,
        autostart: Option<bool>,
    ) -> Option<Action> {
        let (dark, cache_gb) = (config.dark, config.cache_gb);
        let data = cx.data;
        let Some(me) = &data.me else {
            hint(ui, "Lädt …");
            return None;
        };
        let mut out = None;
        centered(ui, 720.0, |ui| {
            card(ui, "Mein Konto", |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                    theme::avatar(ui, cx.images, me, rect);
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&me.email).color(theme::of(ui).muted));
                        ui.horizontal(|ui| {
                            let name = self.name.get_or_insert_with(|| me.name.clone().unwrap_or_default());
                            ui.add(TextEdit::singleline(name).hint_text("Name").desired_width(240.0));
                            let changed = !name.trim().is_empty() && Some(name.trim()) != me.name.as_deref();
                            if ui.add_enabled(changed, Button::new("Sichern")).clicked() {
                                out = Some(Action::Rename(name.trim().to_owned()));
                            }
                        });
                        if ui.button("Profilbild ändern …").clicked() {
                            out = Some(Action::Picture);
                        }
                    });
                });
            });
            card(ui, "Statistiken zur Kontonutzung", |ui| match &data.account {
                Some((n, _)) => {
                    let n64 = |n: u64| crate::thousands(n as u32);
                    let (i, v, t) = (n64(n.images), n64(n.videos), n64(n.total));
                    ui.label(format!("{i} Fotos · {v} Videos · {t} insgesamt"));
                }
                None => drop(ui.label("Lädt …")),
            });
            card(ui, "App-Einstellungen", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Aussehen");
                    for (value, text) in
                        [(None, "Wie das System"), (Some(false), "Hell"), (Some(true), "Dunkel")]
                    {
                        if ui.selectable_label(dark == value, text).clicked() {
                            out = Some(Action::Dark(value));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Bilder-Zwischenspeicher auf diesem Mac");
                    for gb in [2, 5, 10, 20] {
                        if ui.selectable_label(cache_gb == gb, format!("{gb} GB")).clicked() {
                            out = Some(Action::CacheSize(gb));
                        }
                    }
                });
                let mut on = autostart.unwrap_or(false);
                let text = match autostart {
                    Some(_) => "",
                    None => "Geht nur mit der App aus dem Programme-Ordner.",
                };
                ui.add_enabled_ui(autostart.is_some(), |ui| {
                    if view::switch(ui, &mut on, "Bei der Anmeldung am Mac öffnen", text) {
                        out = Some(Action::Autostart(on));
                    }
                });
                let folder = config.watched().map(|w| w.folder.display().to_string());
                let mut on = folder.is_some();
                let text = match &folder {
                    Some(folder) => format!("Überwacht: {folder}"),
                    None => "Alle Fotos und Videos aus einem Ordner deiner Wahl, solange die App läuft. \
                             Die Dateien im Ordner bleiben, wo sie sind."
                        .to_owned(),
                };
                if view::switch(ui, &mut on, "Neue Fotos aus einem Ordner hochladen", &text) {
                    out = Some(Action::Watch(on));
                }
            });
            card(ui, "Verwendete Geräte", |ui| {
                for s in data.account.iter().flat_map(|a| &a.1) {
                    ui.horizontal(|ui| {
                        let kind = [s.device_os.as_deref(), s.device_type.as_deref()];
                        let name: Vec<&str> = kind.into_iter().flatten().filter(|t| !t.is_empty()).collect();
                        let name =
                            if name.is_empty() { "Unbekanntes Gerät".into() } else { name.join(" · ") };
                        ui.label(RichText::new(name).font(theme::medium(14.0)));
                        let used = dates::parse(&s.updated_at).map(dates::full).unwrap_or_default();
                        ui.label(RichText::new(used).small().color(theme::of(ui).muted));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if s.current {
                                ui.label(RichText::new("dieses Gerät").color(theme::of(ui).primary));
                            } else if ui.button("Abmelden").clicked() {
                                out = Some(Action::EndSession(s.id));
                            }
                        });
                    });
                }
            });
            account.show(ui, cx);
        });
        out
    }

    pub fn reset(&mut self) {
        self.name = None;
    }
}

fn queue_name(name: &str) -> &str {
    match name {
        "thumbnailGeneration" => "Vorschaubilder",
        "metadataExtraction" => "Metadaten",
        "videoConversion" => "Videos umwandeln",
        "faceDetection" => "Gesichter finden",
        "facialRecognition" => "Gesichter zuordnen",
        "smartSearch" => "Intelligente Suche",
        "duplicateDetection" => "Duplikate finden",
        "backgroundTask" => "Hintergrundaufgaben",
        "storageTemplateMigration" => "Speichervorlage",
        "migration" => "Migration",
        "search" => "Suche",
        "sidecar" => "Begleitdateien",
        "library" => "Externe Bibliotheken",
        "notifications" => "Benachrichtigungen",
        "backupDatabase" => "Datenbank sichern",
        "ocr" => "Texterkennung",
        "integrityCheck" => "Dateien prüfen",
        "workflow" => "Workflows",
        "editor" => "Bearbeitung",
        other => other,
    }
}

pub fn admin(ui: &mut Ui, cx: &mut Cx) -> Option<Action> {
    let Some((stats, queues)) = &cx.data.admin else {
        hint(ui, "Lädt …");
        return None;
    };
    let mut out = None;
    let n = |n: u64| crate::thousands(n as u32);
    centered(ui, 860.0, |ui| {
        card(ui, "Verwalten", |ui| {
            for (sign, page) in [
                (icon::USER_EDIT, Page::Users),
                (icon::LIBRARY, Page::Libraries),
                (icon::SETTINGS, Page::ServerSettings),
                (icon::WRENCH, Page::Maintenance),
                (icon::CLOUD_OK, Page::Backups),
            ] {
                if link(ui, sign, page.title()) {
                    out = Some(Action::Go(page));
                }
            }
        });
        card(ui, "Server-Statistiken", |ui| {
            let (photos, videos) = (n(stats.photos), n(stats.videos));
            ui.label(format!("{photos} Fotos · {videos} Videos · {}", theme::bytes(stats.usage)));
            ui.add_space(6.0);
            egui::Grid::new("nutzer").striped(true).num_columns(5).spacing([24.0, 8.0]).show(ui, |ui| {
                for title in ["Benutzer", "Fotos", "Videos", "Größe", "Kontingent"] {
                    ui.label(RichText::new(title).font(theme::medium(13.5)));
                }
                ui.end_row();
                for u in &stats.usage_by_user {
                    ui.label(&u.user_name);
                    ui.label(n(u.photos));
                    ui.label(n(u.videos));
                    ui.label(theme::bytes(u.usage));
                    ui.label(u.quota_size_in_bytes.map_or("unbegrenzt".into(), theme::bytes));
                    ui.end_row();
                }
            });
        });
        card(ui, "Server-Tasks", |ui| {
            egui::Grid::new("tasks").striped(true).num_columns(6).spacing([24.0, 8.0]).show(ui, |ui| {
                for title in ["Aufgabe", "Aktiv", "Wartend", "Fehler", "", ""] {
                    ui.label(RichText::new(title).font(theme::medium(13.5)));
                }
                ui.end_row();
                for q in queues {
                    let s = &q.statistics;
                    ui.label(queue_name(&q.name));
                    ui.label(n(s.active));
                    ui.label(n(s.waiting + s.delayed + s.paused));
                    let color = if s.failed > 0 { theme::of(ui).danger } else { theme::of(ui).fg };
                    ui.label(RichText::new(n(s.failed)).color(color));
                    let text = if q.is_paused { "Fortsetzen" } else { "Anhalten" };
                    if ui.button(text).clicked() {
                        out = Some(Action::PauseQueue(q.name.clone(), !q.is_paused));
                    }
                    ui.menu_button("Mehr", |ui| {
                        for (text, command, force) in [
                            ("Starten, nur was fehlt", "start", false),
                            ("Alles neu berechnen", "start", true),
                            ("Wartende entfernen", "empty", false),
                            ("Fehler entfernen", "clear-failed", false),
                        ] {
                            if ui.button(text).clicked() {
                                let body = serde_json::json!({ "command": command, "force": force });
                                let call = Call::put(format!("jobs/{}", q.name), body).what("Server-Task");
                                let call = call.then(|app, _| app.backend.load_admin());
                                if force {
                                    let text = "Das kann den Server lange beschäftigen.";
                                    cx.confirm("Alles neu berechnen?", text, "Starten", call);
                                } else {
                                    cx.call(call);
                                }
                                ui.close();
                            }
                        }
                    });
                    ui.end_row();
                }
            });
        });
    });
    out
}

/// Auswahl eines Albums für die markierten Fotos.
#[derive(Default)]
pub struct AlbumPicker {
    search: String,
    asked: bool,
}

pub enum Picked {
    Cancel,
    Existing(Uuid),
    New(String),
}

impl AlbumPicker {
    pub fn show(&mut self, ctx: &egui::Context, images: &mut Images, data: &Data) -> Option<Picked> {
        let mut out = None;
        let response = egui::Modal::new(Id::unique("album-wahl")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new("Zu Album hinzufügen").font(theme::medium(18.0)));
            ui.add_space(8.0);
            let field = TextEdit::singleline(&mut self.search).hint_text("Suchen oder neuer Name");
            let response = ui.add(field.desired_width(f32::INFINITY));
            if !self.asked {
                response.request_focus();
                self.asked = true;
            }
            let name = self.search.trim();
            let text = name.to_lowercase();
            if !name.is_empty() && ui.button(format!("Neues Album „{name}“")).clicked() {
                out = Some(Picked::New(name.to_owned()));
            }
            ui.add_space(6.0);
            let me = data.me.as_ref().map(|m| m.id);
            let mut list: Vec<&Album> = data
                .albums
                .iter()
                .flatten()
                .filter(|a| me.is_none_or(|me| a.can_edit(me)))
                .filter(|a| a.album_name.to_lowercase().contains(&text))
                .collect();
            list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            ScrollArea::vertical().max_height(320.0).show_rows(ui, 48.0, list.len(), |ui, rows| {
                for album in &list[rows] {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
                    let c = theme::of(ui);
                    if response.hovered() {
                        ui.painter().rect_filled(rect, 10.0, c.hover);
                    }
                    let image =
                        Rect::from_center_size(rect.left_center() + vec2(26.0, 0.0), Vec2::splat(40.0));
                    cover(ui, images, album.album_thumbnail_asset_id.map(Key::cover), image, 8);
                    let at = rect.left_center() + vec2(58.0, 0.0);
                    let font = theme::medium(14.0);
                    ui.painter().text(at, Align2::LEFT_CENTER, &album.album_name, font, c.fg);
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        out = Some(Picked::Existing(album.id));
                    }
                }
            });
            ui.add_space(10.0);
            if ui.button("Abbrechen").clicked() {
                out = Some(Picked::Cancel);
            }
        });
        out.or(response.should_close().then_some(Picked::Cancel))
    }
}
