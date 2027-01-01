//! Gemeinsames für Seiten und Fenster: Zugriff auf Daten, Rückfragen, Formular-Bausteine.

use eframe::egui::{
    self, Align, ComboBox, Id, Layout, Rect, RichText, Sense, TextEdit, Ui, Vec2, pos2, vec2,
};
use serde_json::Value;

use crate::App;
use crate::images::Images;
use crate::pages::Data;
use crate::store::{Call, Store};
use crate::theme::{self, icon};

/// Eine Seite oder der Inhalt eines Fensters.
pub trait View: std::any::Any {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx);

    /// Knöpfe rechts in der Titelzeile (von rechts nach links).
    fn actions(&mut self, _ui: &mut Ui, _cx: &mut Cx) {}

    fn width(&self) -> f32 {
        440.0
    }
}

/// Aktion nach dem Zeichnen, mit Zugriff auf die ganze App.
type Later = Box<dyn FnOnce(&mut App)>;

/// Was eine Ansicht beim Zeichnen benutzen darf.
pub struct Cx<'a> {
    pub store: &'a mut Store,
    pub images: &'a mut Images,
    pub data: &'a Data,
    pub server: &'a str,
    /// Passiert nach dem Zeichnen.
    pub later: Vec<Later>,
    /// Nummer des Fensters, das gerade gezeichnet wird.
    pub window: Option<u64>,
}

impl Cx<'_> {
    pub fn run(&mut self, f: impl FnOnce(&mut App) + 'static) {
        self.later.push(Box::new(f));
    }

    pub fn call(&mut self, call: Call) {
        self.store.call(call);
    }

    /// Schickt ab und schließt das Fenster erst, wenn der Server zugestimmt hat.
    pub fn submit(&mut self, mut call: Call) {
        call.window = self.window;
        let id = self.window;
        self.store.call(call);
        self.run(move |app| {
            if let Some(w) = app.windows.iter_mut().find(|w| Some(w.id) == id) {
                w.busy = true;
            }
        });
    }

    pub fn open(&mut self, view: impl View + 'static) {
        self.run(move |app| app.open_window(Box::new(view)));
    }

    pub fn close(&mut self) {
        let id = self.window;
        self.run(move |app| app.windows.retain(|w| Some(w.id) != id));
    }

    pub fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.run(move |app| app.say(text));
    }

    /// Fragt nach, bevor etwas Endgültiges passiert.
    pub fn confirm(
        &mut self,
        title: impl Into<String>,
        text: impl Into<String>,
        yes: &'static str,
        call: Call,
    ) {
        let (title, text) = (title.into(), text.into());
        self.open(Confirm { title, text, yes, call: Some(call) });
    }

    pub fn copy(&mut self, ui: &Ui, text: impl Into<String>) {
        ui.copy_text(text.into());
        self.say("Kopiert.");
    }
}

pub struct Window {
    pub id: u64,
    pub view: Box<dyn View>,
    /// Wartet auf den Server.
    pub busy: bool,
}

impl Window {
    /// `true` = Fenster schließen (Esc oder Klick daneben).
    pub fn show(&mut self, ctx: &egui::Context, cx: &mut Cx) -> bool {
        cx.window = Some(self.id);
        let response = theme::modal(ctx, Id::unique(("fenster", self.id))).show(ctx, |ui| {
            let width = self.view.width().min(ctx.content_rect().width() - 60.0);
            ui.set_width(width);
            let height = ctx.content_rect().height() - 90.0;
            ui.set_max_height(height);
            ui.add_enabled_ui(!self.busy, |ui| self.view.show(ui, cx));
        });
        response.should_close() && !self.busy
    }
}

struct Confirm {
    title: String,
    text: String,
    yes: &'static str,
    call: Option<Call>,
}

impl View for Confirm {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, &self.title);
        ui.label(&self.text);
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if theme::danger_button(ui, self.yes).clicked()
                && let Some(call) = self.call.take()
            {
                cx.call(call);
                cx.close();
            }
            if ui.button("Abbrechen").clicked() {
                cx.close();
            }
        });
    }
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::medium(18.0)));
    ui.add_space(8.0);
}

pub fn muted(ui: &mut Ui, text: impl Into<String>) {
    let color = theme::of(ui).muted;
    ui.add(egui::Label::new(RichText::new(text).size(13.0).color(color)).wrap());
}

/// „Sichern“ und „Abbrechen“ unten im Fenster; `true` = sichern.
pub fn buttons(ui: &mut Ui, cx: &mut Cx, yes: &str, ready: bool) -> bool {
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        let clicked = ui.add_enabled_ui(ready, |ui| theme::primary_button(ui, yes).clicked()).inner;
        if ui.button("Abbrechen").clicked() {
            cx.close();
        }
        clicked
    })
    .inner
}

/// Beschriftetes Textfeld.
pub fn field(ui: &mut Ui, label: &str, text: &mut String) -> bool {
    input(ui, label, text, false)
}

/// Feld für Geheimes: wird nicht angezeigt.
pub fn secret(ui: &mut Ui, label: &str, text: &mut String) -> bool {
    input(ui, label, text, true)
}

fn input(ui: &mut Ui, label: &str, text: &mut String, hidden: bool) -> bool {
    let name = ui.label(RichText::new(label).size(13.0));
    let edit = TextEdit::singleline(text).password(hidden).desired_width(f32::INFINITY);
    let changed = ui.add(edit).labelled_by(name.id).changed();
    ui.add_space(4.0);
    changed
}

/// Schalter mit Beschriftung links und Erklärung darunter.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str, text: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let space = ui.available_width();
        ui.allocate_ui_with_layout(vec2(space - 60.0, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(space - 60.0);
            ui.add(egui::Label::new(label).wrap());
            if !text.is_empty() {
                muted(ui, text);
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            changed = toggle(ui, on, label);
        });
    });
    ui.add_space(4.0);
    changed
}

pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    let changed = response.clicked();
    if changed {
        *on = !*on;
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *on, label));
    let c = theme::of(ui);
    let t = ui.ctx().animate_bool(response.id, *on);
    let back = if *on { c.primary } else { c.muted.gamma_multiply(0.35) };
    ui.painter().rect_filled(rect, 12.0, back);
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
    let knob = if *on { c.on_primary } else { c.muted };
    ui.painter().circle_filled(pos2(x, rect.center().y), 8.0, knob);
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), 14.0, (1.5, c.primary), egui::StrokeKind::Outside);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    changed
}

/// Auswahlliste; `options` sind (Wert, Beschriftung).
pub fn choice<T: PartialEq + Clone>(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    let now = options.iter().find(|o| o.0 == *value).map_or("–", |o| o.1);
    ComboBox::from_id_salt(id).selected_text(now).width(220.0).show_ui(ui, |ui| {
        for (option, text) in options {
            changed |= ui.selectable_value(value, option.clone(), *text).clicked();
        }
    });
    changed
}

/// Mehrzeiliger Text, eine Angabe pro Zeile.
pub fn lines(ui: &mut Ui, label: &str, list: &mut String, hint: &str) -> bool {
    ui.label(RichText::new(label).size(13.0));
    let edit = TextEdit::multiline(list).hint_text(hint).desired_rows(3).desired_width(f32::INFINITY);
    let changed = ui.add(edit).changed();
    ui.add_space(4.0);
    changed
}

pub fn split_lines(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

/// Leerer Text heißt „keine Angabe“.
pub fn or_null(text: &str) -> Value {
    if text.trim().is_empty() { Value::Null } else { text.trim().into() }
}

/// Lädt oder Fehlermeldung, solange eine Seite keine Daten hat.
pub fn waiting(ui: &mut Ui, cx: &Cx, path: &str) {
    match cx.store.error(path) {
        Some(text) => crate::pages::hint(ui, text),
        None => crate::pages::hint(ui, "Lädt …"),
    }
}

/// Kleines anklickbares Bild, z. B. in Duplikaten.
pub fn picture(ui: &mut Ui, images: &mut Images, photo: &immich_cache::Photo, size: Vec2) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    paint_picture(ui, images, photo, rect, crate::images::Kind::Thumb);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Bild im ganzen Rechteck, überstehende Ränder abgeschnitten.
pub fn paint_picture(
    ui: &Ui,
    images: &mut Images,
    photo: &immich_cache::Photo,
    rect: Rect,
    kind: crate::images::Kind,
) {
    use crate::images::{Key, Kind};
    let texture = images
        .get(Key::new(photo, kind))
        .or_else(|| images.get(Key::new(photo, Kind::Thumb)))
        .or_else(|| images.placeholder(ui.ctx(), photo));
    let Some(t) = texture else {
        ui.painter().rect_filled(rect, 8.0, theme::of(ui).card);
        return;
    };
    let area = rect.width() / rect.height();
    let part = if photo.ratio > area { vec2(area / photo.ratio, 1.0) } else { vec2(1.0, photo.ratio / area) };
    let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
    egui::Image::new((t, rect.size())).uv(uv).corner_radius(8).paint_at(ui, rect);
    if photo.is_video {
        theme::paint_icon(
            ui.painter(),
            rect.right_top() + vec2(-14.0, 14.0),
            icon::PLAY,
            18.0,
            egui::Color32::WHITE,
        );
    }
}
