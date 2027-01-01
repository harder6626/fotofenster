//! Vollansicht: Blättern, Zoomen, Videos und Live-Fotos.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    Align2, Color32, FontId, Id, Key as Kbd, PointerButton, Pos2, Rect, Response, Sense, Ui, Vec2, pos2, vec2,
};
use immich_api::types::Scope;
use immich_cache::Photo;
use uuid::Uuid;

use crate::backend::{AssetEdit, Backend};
use crate::config::{Order, Slideshow};
use crate::images::{Images, Key, Kind};
use crate::theme::{self, icon};
use crate::timeline::{At, Timeline};
use crate::video::Video;

const UV: Rect = Rect { min: Pos2::ZERO, max: pos2(1.0, 1.0) };
const MAX_ZOOM: f32 = 12.0;
const BAR: f32 = 56.0;
/// Erst nach kurzem Verweilen das Video starten, damit schnelles Blättern flüssig bleibt.
const VIDEO_DELAY: Duration = Duration::from_millis(180);
/// Wischweg in Punkten bis zum nächsten Foto.
const SWIPE: f32 = 90.0;

pub enum Action {
    None,
    Close,
    ToggleInfo,
    Fullscreen,
    Edit(AssetEdit),
    DeleteForever,
    AddToAlbum,
    Download,
    /// Fenster oder Aktion aus dem Menü „Mehr“.
    More(More),
    Slideshow,
    Comments,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum More {
    Editor,
    Link,
    Tags,
    Date,
    Place,
    Cover,
    StackTop,
    StackOut,
    Unstack,
}

/// Laufende Diashow.
struct Slide {
    since: Instant,
    paused: bool,
    /// Bild davor, zum Überblenden.
    previous: Option<Photo>,
    /// Zahlenfolge für die zufällige Reihenfolge.
    seed: u64,
    /// Nächstes zufälliges Foto, wird schon vorher geladen.
    next: Option<u32>,
}

pub struct Viewer {
    month: String,
    id: Uuid,
    index: usize,
    zoom: f32,
    pan: Vec2,
    since: Instant,
    video: Option<Video>,
    video_failed: bool,
    swipe: f32,
    swiped: bool,
    /// Ein Dialog ist offen: keine Tasten, Video nicht darüber zeigen.
    pub blocked: bool,
    /// Gesicht, das auf dem Foto umrandet wird (Anteil des Fotos).
    pub highlight: Option<Rect>,
    /// Getippt wird in der Info-Leiste: Tasten gehören nicht dem Foto.
    pub typing: bool,
    /// Gewähltes Foto aus einem Stapel statt des obersten.
    pub variant: Option<Photo>,
    /// Kommentare möglich (geteiltes Album).
    pub comments: bool,
    slide: Option<Slide>,
    /// „Einstellungen“ in der Diashow angeklickt.
    pub settings_wanted: bool,
}

impl Viewer {
    pub fn new(timeline: &Timeline, at: At) -> Option<Self> {
        let id = timeline.photo(at)?.id;
        Some(Self {
            month: timeline.key_of(at).to_owned(),
            id,
            index: at.photo,
            zoom: 1.0,
            pan: Vec2::ZERO,
            since: Instant::now(),
            video: None,
            video_failed: false,
            swipe: 0.0,
            swiped: false,
            blocked: false,
            highlight: None,
            typing: false,
            variant: None,
            comments: false,
            slide: None,
            settings_wanted: false,
        })
    }

    pub fn at(&self, timeline: &Timeline) -> Option<At> {
        timeline.locate(&self.month, self.id, self.index)
    }

    fn go(&mut self, timeline: &Timeline, at: At) {
        if let Some(next) = Self::new(timeline, at) {
            let old = std::mem::replace(self, next);
            (self.swipe, self.swiped) = (old.swipe, old.swiped);
            (self.blocked, self.typing, self.comments) = (old.blocked, old.typing, old.comments);
            self.slide = old.slide;
        }
    }

    pub fn start_slideshow(&mut self) {
        let seed = std::time::UNIX_EPOCH.elapsed().map_or(1, |d| d.as_nanos() as u64) | 1;
        (self.zoom, self.pan) = (1.0, Vec2::ZERO);
        self.slide = Some(Slide { since: Instant::now(), paused: false, previous: None, seed, next: None });
    }

    pub fn in_slideshow(&self) -> bool {
        self.slide.is_some()
    }

    #[expect(clippy::too_many_arguments)]
    /// Diashow: nur das Bild, Bedienung erscheint beim Bewegen der Maus.
    fn slideshow(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        backend: &Arc<Backend>,
        timeline: &mut Timeline,
        images: &mut Images,
        options: &Slideshow,
        mut at: At,
    ) -> Option<Photo> {
        let area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        let mut slide = self.slide.take()?;
        let (mut skip, mut back, mut stop) = (false, false, false);
        let mut pause = false;
        if !self.blocked {
            ui.input(|i| {
                stop = i.key_pressed(Kbd::Escape);
                pause = i.key_pressed(Kbd::Space);
                skip = i.key_pressed(Kbd::ArrowRight);
                back = i.key_pressed(Kbd::ArrowLeft);
            });
        }
        let time = Duration::from_secs(u64::from(options.seconds.max(1)));
        let photo = timeline.photo(at)?.clone();
        // Videos laufen bis zum Ende.
        let video = photo.is_video && !self.video_failed;
        let over = if video {
            self.video.as_ref().is_some_and(Video::finished)
        } else {
            slide.since.elapsed() >= time
        };
        if slide.paused && !video {
            slide.since += Duration::from_secs_f32(ui.input(|i| i.stable_dt));
        }
        let due = skip || over && !slide.paused && !self.blocked;
        let target = match options.order {
            _ if back => timeline.step(at, options.order == Order::Backward),
            Order::Shuffle => {
                let total = timeline.total().max(1);
                let n = *slide.next.get_or_insert_with(|| {
                    // Xorshift: schlicht, aber für eine bunte Mischung genug.
                    slide.seed ^= slide.seed << 13;
                    slide.seed ^= slide.seed >> 7;
                    slide.seed ^= slide.seed << 17;
                    (slide.seed % u64::from(total)) as u32
                });
                timeline.nth(n)
            }
            order => timeline.step(at, order == Order::Forward),
        };
        if let Some(next) = target.and_then(|t| timeline.photo(t)) {
            images.get(Key::new(next, Kind::Preview));
        }
        if due || back {
            match target {
                Some(to) => {
                    slide.previous = options.fade.then(|| photo.clone());
                    (slide.since, slide.next) = (Instant::now(), None);
                    self.slide = Some(slide);
                    self.go(timeline, to);
                    slide = self.slide.take()?;
                    at = to;
                }
                None if !back && timeline.at_end(at, options.order == Order::Forward) => {
                    let first =
                        if options.order == Order::Forward { 0 } else { timeline.total().saturating_sub(1) };
                    match timeline.nth(first) {
                        Some(to) if options.repeat => {
                            slide.since = Instant::now();
                            self.slide = Some(slide);
                            self.go(timeline, to);
                            slide = self.slide.take()?;
                            at = to;
                        }
                        // Der erste Monat lädt noch.
                        None if options.repeat => {}
                        _ => stop = true,
                    }
                }
                // Der nächste Monat lädt noch.
                None => {}
            }
        }
        let photo = timeline.photo(at)?.clone();
        (self.id, self.index) = (photo.id, at.photo);
        let place = |ratio: f32| if options.fill { cover(area, ratio) } else { fit(area, ratio) };
        let fade = if options.fade { (slide.since.elapsed().as_secs_f32() / 0.6).min(1.0) } else { 1.0 };
        let painter = ui.painter().with_clip_rect(area);
        for (photo, alpha) in
            slide.previous.iter().map(|p| (p, 1.0 - fade)).filter(|p| p.1 > 0.0).chain([(&photo, fade)])
        {
            let texture = images
                .get(Key::new(photo, Kind::Preview))
                .or_else(|| images.get(Key::new(photo, Kind::Thumb)))
                .or_else(|| images.placeholder(ui.ctx(), photo));
            if let Some(t) = texture {
                painter.image(t, place(photo.ratio), UV, Color32::WHITE.gamma_multiply(alpha));
            }
        }
        if fade >= 1.0 {
            slide.previous = None;
        }
        self.update_video(
            ui,
            frame,
            backend,
            &photo,
            area.shrink2(vec2(0.0, BAR)),
            area,
            false,
            pause && video,
        );
        if pause {
            slide.paused ^= true;
        }
        if options.progress && !video {
            let part = (slide.since.elapsed().as_secs_f32() / time.as_secs_f32()).clamp(0.0, 1.0);
            let line = Rect::from_min_size(area.left_top(), vec2(area.width() * part, 3.0));
            painter.rect_filled(line, 0.0, Color32::from_white_alpha(200));
        }
        let moving = ui.input(|i| i.pointer.time_since_last_movement() < 2.0);
        if moving && ui.rect_contains_pointer(area) {
            let bar = Rect::from_min_size(area.min + vec2(12.0, 10.0), vec2(150.0, 42.0));
            ui.painter().rect_filled(bar, 21.0, Color32::from_black_alpha(170));
            ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(bar.shrink2(vec2(6.0, 1.0))), |ui| {
                ui.style_mut().visuals = eframe::egui::Visuals::dark();
                ui.horizontal_centered(|ui| {
                    stop |= theme::icon_button(ui, icon::CLOSE, "Diashow beenden (Esc)").clicked();
                    let (sign, text) = if slide.paused {
                        (icon::PLAY, "Weiter (Leertaste)")
                    } else {
                        (icon::PAUSE, "Anhalten (Leertaste)")
                    };
                    if theme::icon_button(ui, sign, text).clicked() {
                        slide.paused ^= true;
                    }
                    if theme::icon_button(ui, icon::SETTINGS, "Einstellungen").clicked() {
                        slide.paused = true;
                        self.settings_wanted = true;
                    }
                });
            });
        } else if !self.blocked {
            ui.set_cursor_icon(eframe::egui::CursorIcon::None);
        }
        let wait = if fade < 1.0 || options.progress {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(100)
        };
        ui.ctx().request_repaint_after(wait);
        if !stop {
            self.slide = Some(slide);
        }
        Some(photo)
    }

    /// Gibt zurück, was die App tun soll, und welches Foto gerade gezeigt wird.
    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        frame: &eframe::Frame,
        backend: &Arc<Backend>,
        timeline: &mut Timeline,
        images: &mut Images,
        options: &Slideshow,
        stack: Option<&serde_json::Value>,
    ) -> (Action, Option<Photo>) {
        let Some(mut at) = self.at(timeline) else { return (Action::Close, None) };
        if self.slide.is_some() {
            return (Action::None, self.slideshow(ui, frame, backend, timeline, images, options, at));
        }
        let area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        let stage = Rect::from_min_max(area.min + vec2(0.0, BAR), area.max);
        let response = ui.interact(stage, Id::unique("buehne"), Sense::click_and_drag());

        let mut action = Action::None;
        let (mut next, mut prev) = (false, false);
        let mut toggle = false;
        ui.input(|i| {
            if self.blocked || self.typing {
                return;
            }
            if i.key_pressed(Kbd::Escape) {
                action = Action::Close;
            }
            next = i.key_pressed(Kbd::ArrowRight);
            prev = i.key_pressed(Kbd::ArrowLeft);
            toggle = i.key_pressed(Kbd::Space);
            if i.key_pressed(Kbd::I) && !i.modifiers.any() {
                action = Action::ToggleInfo;
            }
            if i.key_pressed(Kbd::F) && !i.modifiers.any() {
                action = Action::Fullscreen;
            }
        });
        let (swipe_prev, swipe_next) = self.swipe(ui, &response);
        let (click_prev, click_next) = self.arrows(ui, stage);
        let (prev, next) = (prev || swipe_prev || click_prev, next || swipe_next || click_next);
        if (prev || next)
            && let Some(to) = timeline.step(at, next)
        {
            self.go(timeline, to);
            at = to;
        }
        let Some(photo) = timeline.photo(at).cloned() else { return (Action::Close, None) };
        (self.id, self.index) = (photo.id, at.photo);
        let photo = self.variant.clone().unwrap_or(photo);

        let fit = fit(stage, photo.ratio);
        if !photo.is_video {
            self.zoom(ui, &response, stage, fit);
        }
        let rect = Rect::from_center_size(fit.center() + self.pan, fit.size() * self.zoom);
        self.paint(ui, images, &photo, stage, rect);
        self.preload(timeline, images, at);
        let live = self.toolbar(ui, area, &photo, timeline.scope, &mut action);
        self.update_video(ui, frame, backend, &photo, stage, fit, live, toggle);
        // Die Pfeile liegen über dem Foto.
        self.paint_arrows(ui, stage);
        if let Some(stack) = stack
            && let Some(chosen) = crate::library::stack_strip(ui, images, stack, photo.id, stage)
        {
            (self.zoom, self.pan) = (1.0, Vec2::ZERO);
            (self.video, self.video_failed, self.since) = (None, false, Instant::now());
            self.variant = Some(chosen);
        }
        (action, Some(photo))
    }

    fn paint(&self, ui: &Ui, images: &mut Images, photo: &Photo, stage: Rect, rect: Rect) {
        let painter = ui.painter().with_clip_rect(stage);
        let pixels = rect.width() * ui.pixels_per_point();
        // Original nur beim Hineinzoomen; die Vorschau hat an der langen Seite 1440 Pixel.
        let preview_width = if photo.ratio >= 1.0 { 1440.0 } else { 1440.0 * photo.ratio };
        let full = (self.zoom > 1.01 && pixels > preview_width && !photo.is_video)
            .then(|| images.get(Key::new(photo, Kind::Full)))
            .flatten();
        let texture = full
            .or_else(|| images.get(Key::new(photo, Kind::Preview)))
            .or_else(|| images.get(Key::new(photo, Kind::Thumb)))
            .or_else(|| images.placeholder(ui.ctx(), photo));
        if let Some(t) = texture {
            painter.image(t, rect, UV, Color32::WHITE);
        }
        if let Some(h) = self.highlight {
            let at = |p: Pos2| rect.min + p.to_vec2() * rect.size();
            let frame = Rect::from_min_max(at(h.min), at(h.max));
            painter.rect_stroke(frame, 6.0, (3.0, Color32::WHITE), eframe::egui::StrokeKind::Outside);
        }
        if self.video_failed {
            let font = FontId::proportional(15.0);
            let text = "Dieses Video kann nicht abgespielt werden.";
            painter.text(stage.center(), Align2::CENTER_CENTER, text, font, Color32::WHITE);
        }
    }

    fn preload(&self, timeline: &mut Timeline, images: &mut Images, at: At) {
        let next = timeline.step(at, true);
        let prev = timeline.step(at, false);
        let after = next.and_then(|n| timeline.step(n, true));
        for other in [next, prev, after].into_iter().flatten() {
            if let Some(p) = timeline.photo(other) {
                images.get(Key::new(p, Kind::Preview));
                images.get(Key::new(p, Kind::Thumb));
            }
        }
    }

    /// Waagerechtes Wischen blättert, solange nicht gezoomt ist. Ein Wisch = ein Foto.
    fn swipe(&mut self, ui: &Ui, response: &Response) -> (bool, bool) {
        let (delta, active) = ui.input(|i| (i.smooth_scroll_delta(), i.is_scrolling()));
        if !active {
            self.swipe = 0.0;
            self.swiped = false;
        }
        if self.zoom > 1.01 || !response.contains_pointer() || delta.x.abs() <= delta.y.abs() {
            return (false, false);
        }
        self.swipe += delta.x;
        if self.swiped || self.swipe.abs() < SWIPE {
            return (false, false);
        }
        self.swiped = true;
        (self.swipe > 0.0, self.swipe < 0.0)
    }

    fn zoom(&mut self, ui: &Ui, response: &Response, stage: Rect, fit: Rect) {
        let mut factor = 1.0;
        let mut center = stage.center();
        if response.contains_pointer() {
            let (pinch, scroll, pos) =
                ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta(), i.pointer.hover_pos()));
            center = pos.unwrap_or(center);
            factor = pinch;
            if self.zoom > 1.01 && pinch == 1.0 {
                self.pan += scroll;
            }
        }
        ui.input(|i| {
            if !i.modifiers.command && !self.blocked && !self.typing {
                if i.key_pressed(Kbd::Plus) || i.key_pressed(Kbd::Equals) {
                    factor *= 1.5;
                }
                if i.key_pressed(Kbd::Minus) {
                    factor /= 1.5;
                }
            }
        });
        if response.double_clicked() {
            factor = if self.zoom > 1.01 { 0.0 } else { 3.0 };
        }
        if factor != 1.0 {
            let zoom = (self.zoom * factor).clamp(1.0, MAX_ZOOM);
            // Der Punkt unter dem Zeiger bleibt an seiner Stelle.
            let from = center - fit.center() - self.pan;
            self.pan -= from * (zoom / self.zoom - 1.0);
            self.zoom = zoom;
        }
        if response.dragged_by(PointerButton::Primary) {
            self.pan += response.drag_delta();
        }
        let limit = ((fit.size() * self.zoom - stage.size()) / 2.0).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-limit, limit);
    }

    fn arrow_rects(stage: Rect) -> [Rect; 2] {
        let size = vec2(44.0, 64.0);
        [
            Rect::from_center_size(pos2(stage.left() + 34.0, stage.center().y), size),
            Rect::from_center_size(pos2(stage.right() - 34.0, stage.center().y), size),
        ]
    }

    fn arrows(&self, ui: &Ui, stage: Rect) -> (bool, bool) {
        let [left, right] = Self::arrow_rects(stage);
        let prev = ui.interact(left, Id::unique("zurueck"), Sense::click()).clicked();
        let next = ui.interact(right, Id::unique("weiter"), Sense::click()).clicked();
        (prev, next)
    }

    fn paint_arrows(&self, ui: &Ui, stage: Rect) {
        let moving = ui.input(|i| i.pointer.time_since_last_movement() < 2.0);
        if !moving || !ui.rect_contains_pointer(stage) {
            return;
        }
        ui.ctx().request_repaint_after(Duration::from_secs(2));
        for (rect, dir) in Self::arrow_rects(stage).into_iter().zip([-1.0, 1.0]) {
            let hover = ui.rect_contains_pointer(rect);
            let c = rect.center();
            let painter = ui.painter();
            painter.circle_filled(c, 20.0, Color32::from_black_alpha(if hover { 190 } else { 110 }));
            let tip = c + vec2(5.0 * dir, 0.0);
            let stroke = (2.5, Color32::WHITE);
            painter.line_segment([tip, tip + vec2(-9.0 * dir, -9.0)], stroke);
            painter.line_segment([tip, tip + vec2(-9.0 * dir, 9.0)], stroke);
        }
    }

    /// Obere Leiste. Gibt zurück, ob "LIVE" angeklickt wurde.
    fn toolbar(&mut self, ui: &mut Ui, area: Rect, photo: &Photo, scope: Scope, action: &mut Action) -> bool {
        let bar = Rect::from_min_size(area.min, vec2(area.width(), BAR)).shrink2(vec2(12.0, 8.0));
        let mut live = false;
        ui.scope_builder(eframe::egui::UiBuilder::new().max_rect(bar), |ui| {
            // Die Vollansicht ist immer dunkel, auch im hellen Modus.
            ui.style_mut().visuals = eframe::egui::Visuals::dark();
            ui.horizontal_centered(|ui| {
                // Eine Zelle, weil Knöpfe und Menü sich die Antwort teilen.
                let chosen = std::cell::Cell::new(None);
                let press = |ui: &mut Ui, sign: char, text: &str, what: Action| {
                    if theme::icon_button(ui, sign, text).clicked() {
                        chosen.set(Some(what));
                    }
                };
                press(ui, icon::BACK, "Zurück (Esc)", Action::Close);
                ui.label(crate::dates::full(photo.local_time));
                let right_to_left = eframe::egui::Layout::right_to_left(eframe::egui::Align::Center);
                ui.with_layout(right_to_left, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    match scope {
                        Scope::Trash => {
                            press(ui, icon::DELETE_FOREVER, "Endgültig löschen", Action::DeleteForever);
                            press(ui, icon::RESTORE, "Wiederherstellen", Action::Edit(AssetEdit::Restore));
                        }
                        Scope::Locked => {
                            press(ui, icon::DELETE_FOREVER, "Endgültig löschen", Action::DeleteForever);
                            let unlock = Action::Edit(AssetEdit::Lock(false));
                            press(ui, icon::UNLOCK, "Aus gesperrtem Ordner entfernen", unlock);
                        }
                        Scope::Partner(_) => {}
                        _ => {
                            press(ui, icon::DELETE, "In den Papierkorb", Action::Edit(AssetEdit::Trash));
                            if scope == Scope::Archive {
                                let edit = AssetEdit::Archive(false);
                                press(ui, icon::UNARCHIVE, "Dearchivieren", Action::Edit(edit));
                            } else {
                                let edit = AssetEdit::Archive(true);
                                press(ui, icon::ARCHIVE, "Archivieren", Action::Edit(edit));
                            }
                            press(ui, icon::PLUS, "Zu Album hinzufügen", Action::AddToAlbum);
                            if !photo.is_video && photo.live_video.is_none() {
                                press(
                                    ui,
                                    icon::IMAGE_EDIT,
                                    "Drehen und zuschneiden",
                                    Action::More(More::Editor),
                                );
                            }
                            let (sign, text) = if photo.is_favorite {
                                (icon::HEART_ON, "Favorit entfernen")
                            } else {
                                (icon::HEART, "Favorit")
                            };
                            press(ui, sign, text, Action::Edit(AssetEdit::Favorite(!photo.is_favorite)));
                        }
                    }
                    if !matches!(scope, Scope::Trash | Scope::Partner(_)) {
                        theme::more_menu(ui, |ui| {
                            for (what, text) in self.more(photo, scope) {
                                if ui.button(text).clicked() {
                                    chosen.set(Some(Action::More(what)));
                                    ui.close();
                                }
                            }
                        });
                    }
                    if self.comments {
                        press(ui, icon::COMMENT, "Kommentare", Action::Comments);
                    }
                    press(ui, icon::SLIDESHOW, "Diashow", Action::Slideshow);
                    press(ui, icon::INFO, "Informationen (I)", Action::ToggleInfo);
                    press(ui, icon::DOWNLOAD, "Herunterladen", Action::Download);
                    press(ui, icon::FULLSCREEN, "Vollbild (F)", Action::Fullscreen);
                    if photo.live_video.is_some() {
                        let playing = self.video.is_some();
                        live = ui.selectable_label(playing, "LIVE").on_hover_text("Leertaste").clicked();
                    }
                    if self.zoom > 1.01 && ui.button(format!("{:.0} %", self.zoom * 100.0)).clicked() {
                        (self.zoom, self.pan) = (1.0, Vec2::ZERO);
                    }
                });
                if let Some(chosen) = chosen.take() {
                    *action = chosen;
                }
            });
        });
        live
    }

    /// Einträge im Menü „Mehr“.
    fn more(&self, photo: &Photo, scope: Scope) -> Vec<(More, &'static str)> {
        let mut list = Vec::new();
        if scope != Scope::Locked {
            list.push((More::Link, "Link zum Teilen …"));
        }
        list.extend([
            (More::Tags, "Tags hinzufügen …"),
            (More::Date, "Datum ändern …"),
            (More::Place, "Ort ändern …"),
        ]);
        if matches!(scope, Scope::Album(_)) {
            list.push((More::Cover, "Als Titelbild des Albums"));
        }
        if self.variant.is_some() || photo.stack_count > 0 {
            list.push((More::StackTop, "Im Stapel nach oben legen"));
            list.push((More::StackOut, "Aus dem Stapel nehmen"));
            list.push((More::Unstack, "Stapel auflösen"));
        }
        list
    }

    #[expect(clippy::too_many_arguments)]
    fn update_video(
        &mut self,
        ui: &Ui,
        frame: &eframe::Frame,
        backend: &Arc<Backend>,
        photo: &Photo,
        stage: Rect,
        fit: Rect,
        live: bool,
        toggle: bool,
    ) {
        if self.blocked {
            if let Some(video) = &self.video {
                video.hide();
            }
            return;
        }
        if let Some(video) = &self.video {
            if video.failed() {
                eprintln!("Video kann nicht abgespielt werden");
                self.video_failed = !video.live;
                self.video = None;
            } else if video.live && (video.finished() || live || toggle || self.zoom > 1.01) {
                self.video = None;
            } else {
                // Platz für die Bedienleiste auch bei schmalen Videos.
                video.place(if video.live { fit } else { stage });
                #[cfg(feature = "devtools")]
                video.log();
                if toggle {
                    video.toggle();
                }
                if video.live || !video.visible() {
                    ui.ctx().request_repaint_after(Duration::from_millis(30));
                }
            }
            return;
        }
        if self.video_failed {
            return;
        }
        let source = if photo.is_video {
            let wait = VIDEO_DELAY.saturating_sub(self.since.elapsed());
            if !wait.is_zero() {
                ui.ctx().request_repaint_after(wait);
                return;
            }
            (photo.id, false)
        } else {
            match photo.live_video {
                Some(id) if live || toggle => (id, true),
                _ => return,
            }
        };
        let Some(client) = backend.client() else { return };
        let Some(auth) = client.auth() else { return };
        #[cfg(feature = "devtools")]
        println!("VIDEO öffnen {} live={}", source.0, source.1);
        let (id, is_live) = source;
        self.video = Video::open(frame, &client.video_url(id), auth, is_live);
        self.video_failed = self.video.is_none() && !is_live;
        ui.ctx().request_repaint();
    }
}

/// Füllt die Fläche ganz aus.
fn cover(stage: Rect, ratio: f32) -> Rect {
    let mut size = vec2(stage.width(), stage.width() / ratio);
    if size.y < stage.height() {
        size = vec2(stage.height() * ratio, stage.height());
    }
    Rect::from_center_size(stage.center(), size)
}

fn fit(stage: Rect, ratio: f32) -> Rect {
    let mut size = vec2(stage.width(), stage.width() / ratio);
    if size.y > stage.height() {
        size = vec2(stage.height() * ratio, stage.height());
    }
    Rect::from_center_size(stage.center(), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_ratio_inside_stage() {
        let stage = Rect::from_min_size(pos2(10.0, 48.0), vec2(1000.0, 600.0));
        for ratio in [0.2, 0.75, 1.0, 1.5, 8.0] {
            let r = fit(stage, ratio);
            assert!((r.width() / r.height() - ratio).abs() < 0.01);
            assert!(stage.expand(0.5).contains_rect(r));
        }
    }
}
