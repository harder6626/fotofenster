//! Bild-Editor: drehen, spiegeln, zuschneiden. Das Original bleibt auf dem Server unverändert.

use eframe::egui::epaint::{Mesh, Vertex};
use eframe::egui::{Color32, CursorIcon, Id, Pos2, Rect, Sense, Shape, StrokeKind, Ui, Vec2, pos2, vec2};
use immich_cache::Photo;
use serde_json::{Value, json};

use crate::images::{Key, Kind};
use crate::store::{Call, Json};
use crate::theme::{self, icon};
use crate::view::{self, Cx, View, buttons, title};

const FULL: Rect = Rect { min: Pos2::ZERO, max: pos2(1.0, 1.0) };
const SMALLEST: f32 = 0.05;

/// Der Server schneidet zuerst zu, spiegelt dann und dreht zuletzt (im Uhrzeigersinn).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Edits {
    /// Anteil am ungedrehten Original.
    crop: Rect,
    flip_x: bool,
    flip_y: bool,
    /// Vierteldrehungen im Uhrzeigersinn.
    turns: u8,
}

impl Edits {
    const NONE: Self = Self { crop: FULL, flip_x: false, flip_y: false, turns: 0 };

    fn parse(value: &Value, size: [f32; 2]) -> Self {
        let mut edits = Self::NONE;
        for edit in value.list("edits") {
            let p = &edit["parameters"];
            let n = |k: &str| p[k].as_f64().unwrap_or_default() as f32;
            match edit.text("action") {
                "crop" => {
                    let min = pos2(n("x") / size[0], n("y") / size[1]);
                    let crop = Rect::from_min_size(min, vec2(n("width") / size[0], n("height") / size[1]));
                    edits.crop = crop.intersect(FULL);
                }
                "mirror" if p.text("axis") == "horizontal" => edits.flip_x ^= true,
                "mirror" => edits.flip_y ^= true,
                "rotate" => edits.turns = (edits.turns + (n("angle") / 90.0) as u8) % 4,
                _ => {}
            }
        }
        edits
    }

    fn json(&self, [w, h]: [f32; 2]) -> Vec<Value> {
        let mut list = Vec::new();
        if self.crop != FULL {
            let (x, y) = ((self.crop.min.x * w).round(), (self.crop.min.y * h).round());
            let (cw, ch) = ((self.crop.width() * w).round(), (self.crop.height() * h).round());
            let (cw, ch) = (cw.min(w - x).max(1.0), ch.min(h - y).max(1.0));
            let parameters = json!({ "x": x as u32, "y": y as u32, "width": cw as u32, "height": ch as u32 });
            list.push(json!({ "action": "crop", "parameters": parameters }));
        }
        for (on, axis) in [(self.flip_x, "horizontal"), (self.flip_y, "vertical")] {
            if on {
                list.push(json!({ "action": "mirror", "parameters": { "axis": axis } }));
            }
        }
        if self.turns > 0 {
            let angle = u32::from(self.turns) * 90;
            list.push(json!({ "action": "rotate", "parameters": { "angle": angle } }));
        }
        list
    }

    /// Spiegelt so, wie man das gedrehte Bild gerade sieht.
    fn flip(&mut self, sideways: bool) {
        if sideways == (self.turns % 2 == 0) {
            self.flip_x ^= true;
        } else {
            self.flip_y ^= true;
        }
    }

    /// Punkt im Original (0–1) → Punkt im angezeigten Bild (0–1)
    fn shown(&self, p: Pos2) -> Pos2 {
        let x = if self.flip_x { 1.0 - p.x } else { p.x };
        let y = if self.flip_y { 1.0 - p.y } else { p.y };
        match self.turns {
            0 => pos2(x, y),
            1 => pos2(1.0 - y, x),
            2 => pos2(1.0 - x, 1.0 - y),
            _ => pos2(y, 1.0 - x),
        }
    }

    fn original(&self, p: Pos2) -> Pos2 {
        let (x, y) = match self.turns {
            0 => (p.x, p.y),
            1 => (p.y, 1.0 - p.x),
            2 => (1.0 - p.x, 1.0 - p.y),
            _ => (1.0 - p.y, p.x),
        };
        pos2(if self.flip_x { 1.0 - x } else { x }, if self.flip_y { 1.0 - y } else { y })
    }

    fn shown_crop(&self) -> Rect {
        Rect::from_two_pos(self.shown(self.crop.min), self.shown(self.crop.max))
    }

    fn set_shown_crop(&mut self, crop: Rect) {
        let crop = Rect::from_two_pos(self.original(crop.min), self.original(crop.max)).intersect(FULL);
        // Rundungsfehler sollen keinen Zuschnitt auslösen.
        let all = crop.min.to_vec2().max_elem() < 0.002 && crop.max.x.min(crop.max.y) > 0.998;
        self.crop = if all { FULL } else { crop };
    }
}

pub struct Editor {
    photo: Photo,
    state: Option<(Edits, Edits)>,
    /// Breite zu Höhe des Zuschnitts im angezeigten Bild.
    ratio: Option<f32>,
    /// Gezogene Ecke (links/rechts, oben/unten) oder die ganze Fläche.
    drag: Option<(f32, f32)>,
}

impl Editor {
    pub fn new(photo: Photo) -> Self {
        Self { photo, state: None, ratio: None, drag: None }
    }
}

/// Größe des Originals in Pixeln, so wie es aufrecht steht.
fn size(asset: &Value) -> Option<[f32; 2]> {
    let exif = &asset["exifInfo"];
    let n = |v: &Value| v.as_f64().filter(|n| *n > 0.0).map(|n| n as f32);
    let (w, h) = (n(&exif["exifImageWidth"])?, n(&exif["exifImageHeight"])?);
    let turned = matches!(exif.text("orientation"), "5" | "6" | "7" | "8" | "90" | "-90" | "270");
    Some(if turned { [h, w] } else { [w, h] })
}

/// Größter mittiger Ausschnitt mit diesem Seitenverhältnis. `area` = Verhältnis des ganzen Bildes.
fn centered(ratio: f32, area: f32) -> Rect {
    let size = if ratio > area { vec2(1.0, area / ratio) } else { vec2(ratio / area, 1.0) };
    Rect::from_center_size(pos2(0.5, 0.5), size)
}

/// Zieht an einer Ecke; die gegenüberliegende bleibt stehen.
fn pull(crop: Rect, corner: (f32, f32), by: Vec2, ratio: Option<f32>, area: f32) -> Rect {
    if corner == (0.0, 0.0) {
        let by = by.clamp(-crop.min.to_vec2(), FULL.max - crop.max);
        return crop.translate(by);
    }
    let fixed = pos2(
        if corner.0 < 0.0 { crop.max.x } else { crop.min.x },
        if corner.1 < 0.0 { crop.max.y } else { crop.min.y },
    );
    let room = vec2(
        if corner.0 < 0.0 { fixed.x } else { 1.0 - fixed.x },
        if corner.1 < 0.0 { fixed.y } else { 1.0 - fixed.y },
    );
    let mut size = crop.size() + vec2(by.x * corner.0, by.y * corner.1);
    size = size.clamp(Vec2::splat(SMALLEST).min(room), room);
    if let Some(ratio) = ratio {
        // In Anteilen des Bildes ist ein Quadrat nur bei quadratischen Bildern quadratisch.
        let k = ratio / area;
        size.y = size.x / k;
        if size.y > room.y {
            size = vec2(room.y * k, room.y);
        }
    }
    Rect::from_two_pos(fixed, fixed + vec2(size.x * corner.0, size.y * corner.1))
}

impl View for Editor {
    fn width(&self) -> f32 {
        940.0
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        title(ui, "Bild bearbeiten");
        let (info, known) = (format!("assets/{}", self.photo.id), format!("assets/{}/edits", self.photo.id));
        let (Some(asset), Some(list)) = (cx.store.get(&info), cx.store.get(&known)) else {
            view::waiting(ui, cx, &info);
            buttons(ui, cx, "Sichern", false);
            return;
        };
        let Some(pixels) = size(&asset) else {
            ui.label("Der Server kennt die Größe dieses Bildes nicht. Es lässt sich nicht bearbeiten.");
            buttons(ui, cx, "Sichern", false);
            return;
        };
        let (before, mut edits) = *self.state.get_or_insert_with(|| {
            let edits = Edits::parse(&list, pixels);
            (edits, edits)
        });
        let turned = edits.turns % 2 == 1;
        let area = if turned { pixels[1] / pixels[0] } else { pixels[0] / pixels[1] };
        ui.horizontal_wrapped(|ui| {
            if theme::icon_button(ui, icon::TURN_LEFT, "Nach links drehen").clicked() {
                edits.turns = (edits.turns + 3) % 4;
                self.ratio = self.ratio.map(|r| 1.0 / r);
            }
            if theme::icon_button(ui, icon::TURN_RIGHT, "Nach rechts drehen").clicked() {
                edits.turns = (edits.turns + 1) % 4;
                self.ratio = self.ratio.map(|r| 1.0 / r);
            }
            if theme::icon_button(ui, icon::FLIP_X, "Waagerecht spiegeln").clicked() {
                edits.flip(true);
            }
            if theme::icon_button(ui, icon::FLIP_Y, "Senkrecht spiegeln").clicked() {
                edits.flip(false);
            }
            ui.separator();
            ui.label("Zuschneiden");
            if ui.selectable_label(self.ratio.is_none(), "Frei").clicked() {
                self.ratio = None;
            }
            for (ratio, text) in [
                (area, "Original"),
                (1.0, "1:1"),
                (4.0 / 3.0, "4:3"),
                (3.0 / 2.0, "3:2"),
                (16.0 / 9.0, "16:9"),
                (3.0 / 4.0, "3:4"),
                (2.0 / 3.0, "2:3"),
                (9.0 / 16.0, "9:16"),
            ] {
                let on = self.ratio.is_some_and(|r| (r - ratio).abs() < 0.001);
                if ui.selectable_label(on, text).clicked() {
                    self.ratio = Some(ratio);
                    edits.set_shown_crop(centered(ratio, area));
                }
            }
            if ui.button("Zurücksetzen").clicked() {
                edits = Edits::NONE;
                self.ratio = None;
            }
        });
        ui.add_space(8.0);
        let height = (ui.ctx().content_rect().height() - 290.0).clamp(160.0, 560.0);
        let (stage, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let turned = edits.turns % 2 == 1;
        let area = if turned { pixels[1] / pixels[0] } else { pixels[0] / pixels[1] };
        let stage = stage.shrink(10.0);
        let fit = if area > stage.width() / stage.height() {
            vec2(stage.width(), stage.width() / area)
        } else {
            vec2(stage.height() * area, stage.height())
        };
        let frame = Rect::from_center_size(stage.center(), fit);
        match cx.images.get(Key::new(&self.photo, Kind::Unedited)) {
            Some(texture) => {
                let mut mesh = Mesh::with_texture(texture);
                for uv in [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)] {
                    let pos = frame.min + edits.shown(uv).to_vec2() * fit;
                    mesh.vertices.push(Vertex { pos, uv, color: Color32::WHITE });
                }
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(0, 2, 3);
                ui.painter().add(Shape::mesh(mesh));
                self.crop(ui, &mut edits, frame, area);
            }
            None => {
                ui.painter().rect_filled(frame, 0.0, theme::of(ui).card);
            }
        }
        self.state = Some((before, edits));
        view::muted(ui, "Das Original bleibt erhalten, du kannst alles später zurücksetzen.");
        if buttons(ui, cx, "Sichern", before != edits) {
            let path = format!("assets/{}/edits", self.photo.id);
            let list = edits.json(pixels);
            let call =
                if list.is_empty() { Call::delete(path) } else { Call::put(path, json!({ "edits": list })) };
            let photo = self.photo.clone();
            cx.submit(call.what("Bearbeiten").refresh("assets/").then(move |app, _| app.await_edit(&photo)));
        }
    }
}

impl Editor {
    /// Rahmen mit Griffen zum Zuschneiden.
    fn crop(&mut self, ui: &mut Ui, edits: &mut Edits, frame: Rect, area: f32) {
        let crop = edits.shown_crop();
        let at = |p: Pos2| frame.min + p.to_vec2() * frame.size();
        let rect = Rect::from_min_max(at(crop.min), at(crop.max));
        let shade = Color32::from_black_alpha(150);
        let painter = ui.painter();
        for dark in [
            Rect::from_min_max(frame.min, pos2(frame.max.x, rect.min.y)),
            Rect::from_min_max(pos2(frame.min.x, rect.max.y), frame.max),
            Rect::from_min_max(pos2(frame.min.x, rect.min.y), pos2(rect.min.x, rect.max.y)),
            Rect::from_min_max(pos2(rect.max.x, rect.min.y), pos2(frame.max.x, rect.max.y)),
        ] {
            painter.rect_filled(dark, 0.0, shade);
        }
        for n in [1.0, 2.0] {
            let thin = (1.0, Color32::from_white_alpha(90));
            painter.vline(rect.left() + rect.width() * n / 3.0, rect.y_range(), thin);
            painter.hline(rect.x_range(), rect.top() + rect.height() * n / 3.0, thin);
        }
        painter.rect_stroke(rect, 0.0, (2.0, Color32::WHITE), StrokeKind::Middle);
        let response = ui.interact(frame.expand(10.0), Id::unique("zuschnitt"), Sense::drag());
        let corners = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];
        let place = |c: (f32, f32)| rect.center() + rect.size() * vec2(c.0, c.1) / 2.0;
        for c in corners {
            ui.painter().circle_filled(place(c), 6.0, Color32::WHITE);
        }
        let near = |p: Pos2| corners.into_iter().find(|c| place(*c).distance(p) < 22.0);
        if response.drag_started()
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            self.drag = near(p).or(rect.contains(p).then_some((0.0, 0.0)));
        }
        if let Some(p) = response.hover_pos() {
            match near(p) {
                Some((x, y)) if x == y => ui.set_cursor_icon(CursorIcon::ResizeNwSe),
                Some(_) => ui.set_cursor_icon(CursorIcon::ResizeNeSw),
                None if rect.contains(p) => ui.set_cursor_icon(CursorIcon::Grab),
                None => {}
            }
        }
        if let Some(corner) = self.drag
            && response.dragged()
        {
            edits.set_shown_crop(pull(crop, corner, response.drag_delta() / frame.size(), self.ratio, area));
        }
        if response.drag_stopped() {
            self.drag = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_go_there_and_back() {
        for turns in 0..4 {
            for (flip_x, flip_y) in [(false, false), (true, false), (false, true), (true, true)] {
                let e = Edits { crop: FULL, flip_x, flip_y, turns };
                let p = pos2(0.2, 0.7);
                assert!(e.original(e.shown(p)).distance(p) < 1e-6, "{e:?}");
            }
        }
        // Rechtsdrehung: oben links wandert nach oben rechts.
        let right = Edits { turns: 1, ..Edits::NONE };
        assert_eq!(right.shown(pos2(0.0, 0.0)), pos2(1.0, 0.0));
    }

    #[test]
    fn mirroring_follows_what_is_shown() {
        for turns in 0..4 {
            let mut e = Edits { turns, ..Edits::NONE };
            let before = e.shown(pos2(0.2, 0.7));
            e.flip(true);
            let after = e.shown(pos2(0.2, 0.7));
            assert!((after.x - (1.0 - before.x)).abs() < 1e-6 && (after.y - before.y).abs() < 1e-6);
        }
    }

    #[test]
    fn saved_edits_read_back() {
        let crop = Rect::from_min_max(pos2(0.25, 0.1), pos2(0.75, 0.6));
        let e = Edits { crop, flip_x: true, flip_y: false, turns: 3 };
        let list = e.json([4000.0, 3000.0]);
        let parameters = json!({ "x": 1000, "y": 300, "width": 2000, "height": 1500 });
        assert_eq!(list[0], json!({ "action": "crop", "parameters": parameters }));
        let back = Edits::parse(&json!({ "edits": list }), [4000.0, 3000.0]);
        assert_eq!((back.flip_x, back.flip_y, back.turns), (true, false, 3));
        assert!(back.crop.min.distance(crop.min) < 1e-3 && back.crop.max.distance(crop.max) < 1e-3);
        assert!(Edits::NONE.json([10.0, 10.0]).is_empty());
    }

    #[test]
    fn crop_stays_inside_and_keeps_its_ratio() {
        let area = 1.5;
        let crop = centered(1.0, area);
        assert!((crop.width() * area / crop.height() - 1.0).abs() < 1e-5);
        for corner in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (0.0, 0.0)] {
            for by in [vec2(3.0, 3.0), vec2(-3.0, 1.0), vec2(0.1, -0.2)] {
                for ratio in [None, Some(1.0)] {
                    let r = pull(crop, corner, by, ratio, area);
                    assert!(FULL.expand(1e-4).contains_rect(r), "{r:?}");
                    assert!(r.width() > 0.0 && r.height() > 0.0);
                    if ratio.is_some() {
                        assert!((r.width() * area / r.height() - 1.0).abs() < 1e-3, "{r:?}");
                    }
                }
            }
        }
    }
}
