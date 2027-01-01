//! Zeitleiste: virtuelles Raster, das nur Sichtbares lädt und zeichnet.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::epaint::RectShape;
use eframe::egui::{
    Align2, Color32, CursorIcon, FontId, Id, Key as Kbd, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2,
    pos2, vec2,
};
use immich_api::types::Scope;
use immich_cache::{Month, Photo};
use tokio::task::AbortHandle;
use uuid::Uuid;

use crate::backend::Backend;
use crate::dates;
use crate::images::{Images, Key, Kind};
use crate::layout::{self, Layout, Tile};
use crate::theme::{self, icon};

const MARGIN: f32 = 16.0;
const SCROLLBAR: f32 = 60.0;
/// So viele Bildschirme werden im Voraus geladen.
const AHEAD: f64 = 2.0;
const RETRY: Duration = Duration::from_secs(15);
const UV: Rect = Rect { min: Pos2::ZERO, max: pos2(1.0, 1.0) };

/// Was unter dem Mauszeiger liegt.
enum Hit {
    Photo(usize, Rect),
    /// Häkchen neben einem Tag (Zeit eines Fotos dieses Tages).
    Day(i64),
}

struct MonthView {
    info: Month,
    photos: Option<Arc<Vec<Photo>>>,
    layout: Option<Layout>,
    height: f64,
    job: Option<AbortHandle>,
    retry_at: Option<Instant>,
}

/// Ein Foto in der Zeitleiste: Monat und Position darin.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct At {
    pub month: usize,
    pub photo: usize,
}

pub struct Timeline {
    backend: Arc<Backend>,
    pub scope: Scope,
    /// Unterscheidet Antworten für verschiedene Ansichten; 0 = alle Fotos.
    pub view: u64,
    /// Tastatur gehört gerade einem Dialog oder Textfeld.
    pub keys_blocked: bool,
    months: Vec<MonthView>,
    /// Oberer Bildrand: Monat und Abstand darin. So bleibt das Bild ruhig stehen,
    /// auch wenn sich die Höhe anderer Monate beim Laden ändert.
    top: (usize, f64),
    width: f32,
    row_height: f32,
    view_height: f64,
    scrolling_up: bool,
    smooth: f64,
    /// Liste wurde mindestens einmal geladen.
    pub known: bool,
    /// Ausgewählte Fotos für Sammel-Aktionen.
    pub selected: HashMap<Uuid, Photo>,
    /// Zuletzt angeklickt, für die Auswahl mit Umschalttaste.
    anchor: Option<At>,
    /// Freier Platz über dem ersten Monat, der mitscrollt (Erinnerungen).
    header: f32,
    /// Wo dieser Platz gerade zu sehen ist.
    pub header_rect: Option<Rect>,
}

impl Timeline {
    pub fn new(backend: Arc<Backend>, row_height: f32, scope: Scope, view: u64) -> Self {
        Self {
            backend,
            scope,
            view,
            keys_blocked: false,
            months: Vec::new(),
            top: (0, 0.0),
            width: 0.0,
            row_height,
            view_height: 800.0,
            scrolling_up: false,
            smooth: 0.0,
            known: false,
            selected: HashMap::new(),
            anchor: None,
            header: 0.0,
            header_rect: None,
        }
    }

    pub fn set_header(&mut self, height: f32) {
        let by = f64::from(height - self.header);
        if by == 0.0 {
            return;
        }
        self.header = height;
        if let Some(m) = self.months.first_mut() {
            m.height += by;
            m.layout = None;
            // Ist der Anfang nicht zu sehen, bleibt das Bild ruhig stehen.
            if self.top.0 == 0 && self.top.1 > 0.0 {
                self.top.1 = (self.top.1 + by).max(0.0);
            }
        }
    }

    fn above(&self, month: usize) -> f64 {
        if month == 0 { f64::from(self.header) } else { 0.0 }
    }

    /// Letztes (oder erstes) Foto der ganzen Zeitleiste.
    pub fn at_end(&self, at: At, forward: bool) -> bool {
        if !forward {
            return at.month == 0 && at.photo == 0;
        }
        let count = self.months.get(at.month).and_then(|m| m.photos.as_ref()).map_or(0, |p| p.len());
        at.month + 1 >= self.months.len() && at.photo + 1 >= count
    }

    /// Das `n`-te Foto der ganzen Zeitleiste; `None`, solange der Monat noch lädt.
    pub fn nth(&mut self, n: u32) -> Option<At> {
        let mut left = n as usize;
        for month in 0..self.months.len() {
            let count = self.months[month].info.count as usize;
            if left < count {
                self.ensure_data(month);
                let len = self.months[month].photos.as_ref()?.len();
                return Some(At { month, photo: left.min(len.checked_sub(1)?) });
            }
            left -= count;
        }
        None
    }

    pub fn clear(&mut self) {
        for m in &self.months {
            if let Some(job) = &m.job {
                job.abort();
            }
        }
        self.months.clear();
        self.top = (0, 0.0);
        self.known = false;
        self.clear_selection();
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    /// Wählt alle bereits geladenen Fotos aus.
    pub fn select_all(&mut self) {
        for photo in self.months.iter().filter_map(|m| m.photos.as_ref()).flat_map(|p| p.iter()) {
            self.selected.insert(photo.id, photo.clone());
        }
    }

    /// Nimmt Fotos sofort heraus; die Zahlen vom Server folgen beim nächsten Abgleich.
    pub fn remove(&mut self, ids: &HashSet<Uuid>) {
        self.change(ids, |photos| photos.retain(|p| !ids.contains(&p.id)));
        self.selected.retain(|id, _| !ids.contains(id));
        self.anchor = None;
        let empty = |m: &MonthView| m.photos.as_ref().is_some_and(|p| p.is_empty());
        if self.months.iter().any(empty) {
            let (top, above) = (self.top.0, self.months.iter().take(self.top.0).filter(|m| empty(m)).count());
            self.months.retain(|m| !empty(m));
            self.top.0 = (top - above).min(self.months.len().saturating_sub(1));
        }
    }

    pub fn set_favorite(&mut self, ids: &HashSet<Uuid>, on: bool) {
        self.change(ids, |photos| {
            photos.iter_mut().filter(|p| ids.contains(&p.id)).for_each(|p| p.is_favorite = on);
        });
        self.selected.iter_mut().filter(|(id, _)| ids.contains(id)).for_each(|(_, p)| p.is_favorite = on);
    }

    fn change(&mut self, ids: &HashSet<Uuid>, change: impl Fn(&mut Vec<Photo>)) {
        for m in &mut self.months {
            if let Some(photos) = &mut m.photos
                && photos.iter().any(|p| ids.contains(&p.id))
            {
                change(Arc::make_mut(photos));
                m.info.count = photos.len() as u32;
                m.layout = None;
            }
        }
    }

    /// Hängt Suchergebnisse an.
    pub fn append(&mut self, mut photos: Vec<Photo>) {
        self.known = true;
        if self.months.is_empty() {
            let info = Month { key: String::new(), count: 0, cached: true, stale: 0 };
            let photos = Some(Arc::default());
            self.months.push(MonthView {
                info,
                photos,
                layout: None,
                height: 0.0,
                job: None,
                retry_at: None,
            });
        }
        let m = &mut self.months[0];
        let list = Arc::make_mut(m.photos.get_or_insert_default());
        let known: HashSet<Uuid> = list.iter().map(|p| p.id).collect();
        photos.retain(|p| !known.contains(&p.id));
        list.append(&mut photos);
        m.info.count = list.len() as u32;
        m.layout = None;
    }

    /// Bald am Ende der Liste: Zeit für die nächste Seite.
    pub fn near_end(&self) -> bool {
        let below: f64 = self.months.iter().skip(self.top.0).map(|m| m.height).sum::<f64>() - self.top.1;
        below < self.view_height * 3.0
    }

    pub fn total(&self) -> u32 {
        self.months.iter().map(|m| m.info.count).sum()
    }

    /// Neue Monatsliste, geladene Fotos werden behalten.
    pub fn set_months(&mut self, list: Vec<Month>) {
        let top_key = self.months.get(self.top.0).map(|m| m.info.key.clone());
        let at_start = self.top.0 == 0 && self.top.1 < 1.0;
        let mut old: HashMap<String, MonthView> =
            self.months.drain(..).map(|m| (m.info.key.clone(), m)).collect();
        self.months = list
            .into_iter()
            .map(|info| match old.remove(&info.key) {
                Some(m) => MonthView { info, ..m },
                None => MonthView {
                    height: f64::from(layout::estimate(info.count, self.width, self.row_height)),
                    info,
                    photos: None,
                    layout: None,
                    job: None,
                    retry_at: None,
                },
            })
            .collect();
        // Der neueste Monat kann ein anderer sein: Platz für die Erinnerungen neu verteilen.
        if self.header > 0.0 {
            for (i, m) in self.months.iter_mut().enumerate() {
                let above = if i == 0 { f64::from(self.header) } else { 0.0 };
                let height = match &m.layout {
                    Some(l) => l.height,
                    None => layout::estimate(m.info.count, self.width, self.row_height),
                };
                m.height = f64::from(height) + above;
            }
        }
        for job in old.into_values().filter_map(|m| m.job) {
            job.abort();
        }
        self.known = true;
        if at_start {
            self.top = (0, 0.0);
        } else if let Some(key) = top_key {
            // Schlüssel sind absteigend sortiert.
            let i = self.months.partition_point(|m| m.info.key > key);
            let same = self.months.get(i).is_some_and(|m| m.info.key == key);
            self.top = (i.min(self.months.len().saturating_sub(1)), if same { self.top.1 } else { 0.0 });
        }
    }

    pub fn month_loaded(
        &mut self,
        key: &str,
        photos: Option<Arc<Vec<Photo>>>,
        fetched: bool,
        still_stale: bool,
    ) {
        let Some(i) = self.find_month(key) else { return };
        let m = &mut self.months[i];
        m.job = None;
        match photos {
            Some(photos) => {
                m.photos = Some(photos);
                m.layout = None;
                m.retry_at = None;
                if fetched {
                    m.info.cached = true;
                    if !still_stale {
                        m.info.stale = 0;
                    }
                }
            }
            // Cache-Eintrag unlesbar: vom Server holen.
            None if !fetched => m.info.cached = false,
            None => {
                m.retry_at = Some(Instant::now() + RETRY);
                self.backend.ctx.request_repaint_after(RETRY);
            }
        }
    }

    /// Nach dem Anmelden oder wieder online: nicht länger warten.
    pub fn retry(&mut self) {
        for m in &mut self.months {
            m.retry_at = None;
        }
    }

    fn find_month(&self, key: &str) -> Option<usize> {
        let i = self.months.partition_point(|m| m.info.key.as_str() > key);
        (self.months.get(i)?.info.key == key).then_some(i)
    }

    /// Findet ein Foto wieder, auch wenn sich der Monat geändert hat.
    pub fn locate(&self, key: &str, id: Uuid, hint: usize) -> Option<At> {
        let month = self.find_month(key)?;
        let photos = self.months[month].photos.as_ref()?;
        let photo = match photos.get(hint) {
            Some(p) if p.id == id => hint,
            _ => photos.iter().position(|p| p.id == id).unwrap_or(hint.min(photos.len().checked_sub(1)?)),
        };
        Some(At { month, photo })
    }

    pub fn photo(&self, at: At) -> Option<&Photo> {
        self.months.get(at.month)?.photos.as_ref()?.get(at.photo)
    }

    pub fn key_of(&self, at: At) -> &str {
        &self.months[at.month].info.key
    }

    /// Nachbar-Foto über Monatsgrenzen hinweg. Lädt den Nachbar-Monat, falls nötig.
    pub fn step(&mut self, at: At, forward: bool) -> Option<At> {
        let len = self.months.get(at.month)?.photos.as_ref()?.len();
        if forward && at.photo + 1 < len {
            return Some(At { photo: at.photo + 1, ..at });
        }
        if !forward && at.photo > 0 {
            return Some(At { photo: at.photo - 1, ..at });
        }
        let mut month = at.month;
        loop {
            month = if forward { month + 1 } else { month.checked_sub(1)? };
            self.months.get(month)?;
            self.ensure_data(month);
            let len = self.months[month].photos.as_ref()?.len();
            if len > 0 {
                return Some(At { month, photo: if forward { 0 } else { len - 1 } });
            }
        }
    }

    /// Lädt fehlende oder veraltete Daten eines Monats.
    fn ensure_data(&mut self, i: usize) {
        let m = &mut self.months[i];
        if m.job.is_some() || m.retry_at.is_some_and(|t| t > Instant::now()) {
            return;
        }
        if m.photos.is_none() && m.info.cached {
            m.job = Some(self.backend.load_month(self.view, self.scope, &m.info, false));
        } else if (!m.info.cached || m.info.stale > 0) && self.backend.client().is_some() {
            m.job = Some(self.backend.load_month(self.view, self.scope, &m.info, true));
        }
    }

    /// Berechnet die Anordnung eines Monats, falls nötig, und gibt seine Höhe zurück.
    fn ensure_layout(&mut self, i: usize) -> f64 {
        let above = self.above(i);
        let m = &mut self.months[i];
        if m.layout.is_none()
            && let Some(photos) = &m.photos
        {
            let l = match self.scope {
                Scope::List => Layout::flat(photos, 14.0, self.width, self.row_height),
                Scope::Recent => Layout::flat(photos, layout::MONTH_HEADER, self.width, self.row_height),
                _ => Layout::new(photos, self.width, self.row_height),
            };
            let height = f64::from(l.height) + above;
            if self.top.0 == i && m.height > above && self.top.1 > above && self.scope != Scope::List {
                self.top.1 = above + (self.top.1 - above) * (height - above) / (m.height - above);
            }
            m.height = height;
            m.layout = Some(l);
        }
        m.height
    }

    fn resize(&mut self, width: f32, row_height: f32) {
        if (self.width - width).abs() < 0.5 && self.row_height == row_height {
            return;
        }
        self.width = width;
        self.row_height = row_height;
        for (i, m) in self.months.iter_mut().enumerate() {
            m.layout = None;
            let above = if i == 0 { f64::from(self.header) } else { 0.0 };
            let height = f64::from(layout::estimate(m.info.count, width, row_height)) + above;
            if self.top.0 == i && m.height > above && self.top.1 > above {
                self.top.1 = above + (self.top.1 - above) * (height - above) / (m.height - above);
            }
            m.height = height;
        }
    }

    pub fn scroll_to_start(&mut self) {
        self.top = (0, 0.0);
        self.smooth = 0.0;
    }

    fn scroll_by(&mut self, delta: f64) {
        if self.months.is_empty() || delta == 0.0 {
            return;
        }
        self.scrolling_up = delta < 0.0;
        self.top.1 += delta;
        self.normalize();
    }

    fn normalize(&mut self) {
        loop {
            let (i, y) = self.top;
            let height = self.ensure_layout(i);
            if y < 0.0 {
                if i == 0 {
                    self.top = (0, 0.0);
                    break;
                }
                let above = self.ensure_layout(i - 1);
                self.top = (i - 1, y + above);
            } else if y >= height && i + 1 < self.months.len() {
                self.top = (i + 1, y - height);
            } else {
                break;
            }
        }
        // Nicht über das Ende hinaus.
        let mut below = -self.top.1;
        for i in self.top.0..self.months.len() {
            below += self.ensure_layout(i);
            if below >= self.view_height {
                return;
            }
        }
        let (mut i, mut y) = (self.top.0, self.top.1 - (self.view_height - below));
        while y < 0.0 && i > 0 {
            i -= 1;
            y += self.ensure_layout(i);
        }
        self.top = (i, y.max(0.0));
    }

    /// Sorgt dafür, dass ein Foto zu sehen ist (nach dem Schließen der Vollansicht).
    pub fn reveal(&mut self, at: At) {
        if at.month >= self.months.len() {
            return;
        }
        self.ensure_layout(at.month);
        let Some(tile) = self.months[at.month].layout.as_ref().and_then(|l| l.tiles.get(at.photo).copied())
        else {
            return;
        };
        let y = f64::from(tile.y) + self.above(at.month);
        // Lage relativ zum oberen Rand.
        let (top, offset) = self.top;
        let between = |r: std::ops::Range<usize>| r.map(|i| self.months[i].height).sum::<f64>();
        let rel = if at.month >= top {
            between(top..at.month) + y - offset
        } else {
            y - between(at.month..top) - offset
        };
        if rel < 0.0 || rel + f64::from(tile.h) > self.view_height {
            self.top = (at.month, y - (self.view_height - f64::from(tile.h)) / 2.0);
            self.normalize();
        }
    }

    /// Zeichnet die Zeitleiste. Gibt ein angeklicktes Foto zurück.
    pub fn show(&mut self, ui: &mut Ui, images: &mut Images, row_height: f32) -> Option<At> {
        let area = ui.available_rect_before_wrap();
        let bar = Rect::from_min_max(pos2(area.right() - SCROLLBAR, area.top()), area.max);
        let grid = Rect::from_min_max(area.min, pos2(bar.left(), area.bottom()));
        self.view_height = f64::from(grid.height());
        self.resize((grid.width() - MARGIN * 2.0).max(100.0), row_height);
        if self.months.is_empty() {
            return None;
        }

        let response = ui.interact(grid, Id::unique("raster"), Sense::click());
        self.handle_input(ui, response.contains_pointer() || ui.rect_contains_pointer(bar));
        self.scrollbar(ui, bar);
        self.normalize();

        let visible = self.load_visible();
        let painter = ui.painter().with_clip_rect(grid);
        let pointer = response.hover_pos();
        let origin = grid.min + vec2(MARGIN, 0.0);
        let mut hovered = None;
        let mut check = None;
        let mut day = None;
        self.header_rect = None;
        for &(i, mut y) in &visible {
            if i == 0 && self.header > 0.0 {
                let place = Rect::from_min_size(origin + vec2(0.0, y as f32), vec2(self.width, self.header));
                self.header_rect = Some(place).filter(|r| r.bottom() > grid.top() && r.top() < grid.bottom());
                y += f64::from(self.header);
            }
            let top = origin + vec2(0.0, y as f32);
            if y < self.view_height
                && let Some(hit) = self.paint_month(&painter, images, i, top, grid, pointer)
            {
                match hit {
                    Hit::Photo(photo, rect) => {
                        hovered = Some(At { month: i, photo });
                        check = Some(Rect::from_min_size(rect.min, Vec2::splat(36.0)));
                    }
                    Hit::Day(time) => day = Some((i, time)),
                }
            }
        }
        self.prefetch(images, &visible);

        if let Some((month, time)) = day
            && response.clicked()
        {
            self.toggle_day(month, time);
        }
        if hovered.is_some() || day.is_some() {
            ui.set_cursor_icon(CursorIcon::PointingHand);
        }
        let at = hovered.filter(|_| response.clicked())?;
        let (shift, command) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
        let on_check = pointer.is_some_and(|p| check.is_some_and(|c| c.contains(p)));
        if shift && let Some(anchor) = self.anchor {
            self.select_range(anchor, at);
        } else if !self.selected.is_empty() || command || on_check {
            self.toggle(at);
        } else {
            return Some(at);
        }
        None
    }

    fn toggle(&mut self, at: At) {
        let Some(photo) = self.photo(at).cloned() else { return };
        if self.selected.remove(&photo.id).is_none() {
            self.selected.insert(photo.id, photo);
        }
        self.anchor = Some(at);
    }

    fn select_range(&mut self, a: At, b: At) {
        let order = |at: At| (at.month, at.photo);
        let (from, to) = if order(a) <= order(b) { (a, b) } else { (b, a) };
        for month in from.month..=to.month.min(self.months.len().saturating_sub(1)) {
            let Some(photos) = self.months[month].photos.clone() else { continue };
            let start = if month == from.month { from.photo } else { 0 };
            let end = if month == to.month { to.photo + 1 } else { photos.len() };
            for photo in photos.iter().take(end).skip(start) {
                self.selected.insert(photo.id, photo.clone());
            }
        }
        self.anchor = Some(b);
    }

    /// Wählt einen ganzen Tag aus oder wieder ab.
    fn toggle_day(&mut self, month: usize, time: i64) {
        let Some(photos) = self.months[month].photos.clone() else { return };
        let day: Vec<&Photo> =
            photos.iter().filter(|p| dates::day_of(p.local_time) == dates::day_of(time)).collect();
        if day.iter().all(|p| self.selected.contains_key(&p.id)) {
            day.iter().for_each(|p| drop(self.selected.remove(&p.id)));
        } else {
            self.selected.extend(day.into_iter().map(|p| (p.id, p.clone())));
        }
    }

    fn handle_input(&mut self, ui: &Ui, pointer_over: bool) {
        let page = self.view_height * 0.9;
        let (mut delta, mut smooth) = (0.0, 0.0);
        let (mut home, mut end) = (false, false);
        ui.input(|i| {
            if pointer_over && i.zoom_delta() == 1.0 {
                delta = -f64::from(i.smooth_scroll_delta().y);
            }
            if self.keys_blocked {
                return;
            }
            if i.modifiers.command {
                home = i.key_pressed(Kbd::ArrowUp);
                end = i.key_pressed(Kbd::ArrowDown);
                return;
            }
            home = i.key_pressed(Kbd::Home);
            end = i.key_pressed(Kbd::End);
            let row = f64::from(self.row_height);
            smooth += row * f64::from(i.num_presses(Kbd::ArrowDown) as u32);
            smooth -= row * f64::from(i.num_presses(Kbd::ArrowUp) as u32);
            let back = i.modifiers.shift;
            if i.key_pressed(Kbd::PageDown) || (i.key_pressed(Kbd::Space) && !back) {
                smooth += page;
            }
            if i.key_pressed(Kbd::PageUp) || (i.key_pressed(Kbd::Space) && back) {
                smooth -= page;
            }
        });
        if home {
            self.scroll_to_start();
        }
        if end {
            self.smooth = 0.0;
            let last = self.months.len() - 1;
            self.top = (last, self.months[last].height);
        }
        if delta != 0.0 {
            self.smooth = 0.0;
        }
        self.smooth += smooth;
        if self.smooth != 0.0 {
            // Tastatur-Sprünge weich auslaufen lassen.
            let dt = f64::from(ui.input(|i| i.stable_dt)).min(0.05);
            let mut part = self.smooth * (1.0 - (-dt * 18.0).exp());
            if self.smooth.abs() < 0.5 {
                part = self.smooth;
            }
            self.smooth -= part;
            delta += part;
            ui.ctx().request_repaint();
        }
        self.scroll_by(delta);
    }

    /// Lädt Monate im sichtbaren Bereich plus Vorlauf. Gibt (Monat, Lage) zurück, Sichtbares zuerst.
    fn load_visible(&mut self) -> Vec<(usize, f64)> {
        let ahead = self.view_height * AHEAD;
        let mut list = Vec::new();
        let mut y = -self.top.1;
        for i in self.top.0..self.months.len() {
            if y > self.view_height + ahead {
                break;
            }
            self.ensure_data(i);
            let height = self.ensure_layout(i);
            if i == self.top.0 {
                y = -self.top.1;
            }
            list.push((i, y));
            y += height;
        }
        let mut y = -self.top.1;
        for i in (0..self.top.0).rev() {
            if y < -ahead {
                break;
            }
            self.ensure_data(i);
            y -= self.ensure_layout(i);
            list.push((i, y));
        }
        // Abrufe für weit entfernte Monate abbrechen (schnelles Scrollen).
        let (min, max) = list.iter().fold((usize::MAX, 0), |(a, b), (i, _)| (a.min(*i), b.max(*i)));
        for (i, m) in self.months.iter_mut().enumerate() {
            if (i + 1 < min || i > max + 1)
                && let Some(job) = m.job.take()
            {
                job.abort();
            }
        }
        list
    }

    /// Fotos, deren Kacheln zwischen `from` und `to` liegen (relativ zum Monat).
    fn tiles_between(layout: &Layout, from: f64, to: f64) -> std::ops::Range<usize> {
        let start = layout.tiles.partition_point(|t| f64::from(t.y + t.h) < from);
        let end = layout.tiles.partition_point(|t| f64::from(t.y) < to);
        start..end.max(start)
    }

    fn paint_month(
        &self,
        painter: &Painter,
        images: &mut Images,
        i: usize,
        top: Pos2,
        clip: Rect,
        pointer: Option<Pos2>,
    ) -> Option<Hit> {
        let m = &self.months[i];
        let visuals = painter.ctx().global_style().visuals.clone();
        let strong = visuals.strong_text_color();
        painter.text(
            top + vec2(0.0, layout::MONTH_HEADER - 12.0),
            Align2::LEFT_BOTTOM,
            dates::month_title(&m.info.key),
            theme::medium(20.0),
            strong,
        );
        let (Some(layout), Some(photos)) = (&m.layout, &m.photos) else {
            // Noch nicht geladen: graue Flächen in passender Höhe.
            let (w, h) = (self.row_height * 1.25, self.row_height + layout::GAP);
            let mut y = layout::MONTH_HEADER + layout::DAY_HEADER;
            while f64::from(y + h) < m.height - self.above(i) {
                if (top.y + y + h) >= clip.top() && top.y + y <= clip.bottom() {
                    let mut x = 0.0;
                    while x + w <= self.width {
                        let r = Rect::from_min_size(top + vec2(x, y), vec2(w, self.row_height));
                        painter.rect_filled(r, 0.0, visuals.faint_bg_color);
                        x += w + layout::GAP;
                    }
                }
                y += h;
            }
            return None;
        };
        let colors = theme::colors(visuals.dark_mode);
        let mut hovered = None;
        let mut first = 0;
        for (d, day) in layout.days.iter().enumerate() {
            let pos = top + vec2(day.x, day.y + layout::DAY_HEADER - 8.0);
            let time = photos[first].local_time;
            first += photos[first..].partition_point(|p| dates::day_of(p.local_time) == dates::day_of(time));
            if pos.y > clip.top() - 40.0 && pos.y < clip.bottom() + 40.0 {
                let end = layout.days.get(d + 1).filter(|n| n.y == day.y).map_or(self.width, |n| n.x - 8.0);
                let line = Rect::from_min_max(pos - vec2(0.0, 24.0), pos2(top.x + end, pos.y + 4.0));
                let mut pos = pos;
                if pointer.is_some_and(|p| line.contains(p)) {
                    let all = photos[..first]
                        .iter()
                        .rev()
                        .take_while(|p| dates::day_of(p.local_time) == dates::day_of(time))
                        .all(|p| self.selected.contains_key(&p.id));
                    let color = if all { colors.primary } else { colors.muted };
                    theme::paint_icon(painter, pos + vec2(9.0, -9.0), icon::CHECK_CIRCLE, 20.0, color);
                    pos.x += 26.0;
                    hovered = Some(Hit::Day(time));
                }
                painter.text(pos, Align2::LEFT_BOTTOM, &day.title, theme::medium(14.0), visuals.text_color());
            }
        }
        let from = f64::from(clip.top() - top.y);
        let range = Self::tiles_between(layout, from, f64::from(clip.bottom() - top.y));
        for n in range {
            let Tile { x, y, w, h } = layout.tiles[n];
            let tile = Rect::from_min_size(top + vec2(x, y), vec2(w, h));
            let photo = &photos[n];
            let chosen = self.selected.contains_key(&photo.id);
            let mut rect = tile;
            let mut round = 0.0;
            if chosen {
                painter.rect_filled(tile, 0.0, colors.chosen);
                rect = tile.shrink((tile.width().min(tile.height()) * 0.07).min(14.0));
                round = 12.0;
            }
            let texture =
                images.get(Key::new(photo, Kind::Thumb)).or_else(|| images.placeholder(painter.ctx(), photo));
            match texture {
                Some(t) if chosen => {
                    let shape = RectShape::filled(rect, round, Color32::WHITE).with_texture(t, UV);
                    painter.add(shape);
                }
                Some(t) => {
                    painter.image(t, rect, UV, Color32::WHITE);
                }
                None => {
                    painter.rect_filled(rect, round, visuals.faint_bg_color);
                }
            }
            let hover = pointer.is_some_and(|p| tile.contains(p));
            if hover {
                hovered = Some(Hit::Photo(n, tile));
                painter.rect_filled(rect, round, Color32::from_black_alpha(40));
            }
            badges(painter, rect, photo);
            if hover || !self.selected.is_empty() {
                let center = tile.min + Vec2::splat(20.0);
                if chosen {
                    painter.circle_filled(center, 9.0, colors.on_primary);
                }
                let color = if chosen { colors.primary } else { Color32::from_white_alpha(200) };
                theme::paint_icon(painter, center, icon::CHECK_CIRCLE, 24.0, color);
            }
        }
        hovered
    }

    /// Meldet Bilder kurz vor dem Sichtbereich an, in Scroll-Richtung zuerst.
    fn prefetch(&self, images: &mut Images, visible: &[(usize, f64)]) {
        let (view, ahead) = (self.view_height, self.view_height * AHEAD);
        let below = (view, view + ahead);
        let above = (-ahead, 0.0);
        let order = if self.scrolling_up { [above, below] } else { [below, above] };
        for (from, to) in order {
            for &(i, y) in visible {
                let m = &self.months[i];
                if let (Some(layout), Some(photos)) = (&m.layout, &m.photos) {
                    for n in Self::tiles_between(layout, from - y, to - y) {
                        images.get(Key::new(&photos[n], Kind::Thumb));
                    }
                }
            }
        }
    }

    fn scrollbar(&mut self, ui: &Ui, bar: Rect) {
        let response = ui.interact(bar, Id::unique("jahre"), Sense::click_and_drag());
        let inner = bar.shrink2(vec2(0.0, 10.0));
        let total: f64 = self.months.iter().map(|m| m.height).sum();
        let span = (total - self.view_height).max(1.0);
        let scale = f64::from(inner.height()) / span;

        let pointer = response.interact_pointer_pos().or(response.hover_pos());
        if response.is_pointer_button_down_on()
            && let Some(p) = pointer
        {
            let mut y = f64::from((p.y - inner.top()).clamp(0.0, inner.height())) / scale;
            let mut i = 0;
            while i + 1 < self.months.len() && y >= self.months[i].height {
                y -= self.months[i].height;
                i += 1;
            }
            self.smooth = 0.0;
            self.top = (i, y);
        }

        let visuals = ui.visuals();
        let painter = ui.painter();
        let right = bar.right() - 12.0;
        let y_of = |offset: f64| inner.top() + (offset * scale).min(f64::from(inner.height())) as f32;
        let (mut offset, mut last_label) = (0.0, f32::MIN);
        let mut year = "";
        let mut current = 0.0;
        for (i, m) in self.months.iter().enumerate() {
            let y = y_of(offset);
            if i == self.top.0 {
                current = offset + self.top.1;
            }
            if dates::year(&m.info.key) != year {
                year = dates::year(&m.info.key);
                if y - last_label > 18.0 && !year.is_empty() {
                    last_label = y;
                    let font = FontId::proportional(12.0);
                    painter.text(pos2(right, y), Align2::RIGHT_CENTER, year, font, visuals.text_color());
                }
            }
            offset += m.height;
        }
        let y = y_of(current);
        let accent = visuals.selection.bg_fill;
        painter.hline(bar.left() + 4.0..=bar.left() + 18.0, y, (3.0, accent));

        if self.scope != Scope::List
            && let Some(p) = pointer.filter(|_| response.hovered() || response.is_pointer_button_down_on())
        {
            let target = f64::from((p.y - inner.top()).clamp(0.0, inner.height())) / scale;
            let mut sum = 0.0;
            let month = self.months.iter().find(|m| {
                sum += m.height;
                sum > target
            });
            if let Some(m) = month.or(self.months.last()) {
                let font = FontId::proportional(14.0);
                let text = dates::month_title(&m.info.key);
                let galley = painter.layout_no_wrap(text, font, visuals.strong_text_color());
                let size = galley.size() + vec2(20.0, 12.0);
                let y = p.y.clamp(bar.top() + size.y / 2.0, bar.bottom() - size.y / 2.0);
                let rect = Rect::from_center_size(pos2(bar.left() - size.x / 2.0, y), size);
                let painter = ui.ctx().layer_painter(eframe::egui::LayerId::new(
                    eframe::egui::Order::Foreground,
                    Id::unique("monat"),
                ));
                painter.rect_filled(rect, 8.0, visuals.extreme_bg_color);
                painter.galley(rect.min + vec2(10.0, 6.0), galley, Color32::PLACEHOLDER);
            }
        }
    }
}

fn badges(painter: &Painter, rect: Rect, photo: &Photo) {
    let shadow_text = |pos: Pos2, align: Align2, text: &str| {
        let font = FontId::proportional(12.5);
        painter.text(pos + Vec2::splat(1.0), align, text, font.clone(), Color32::from_black_alpha(160));
        painter.text(pos, align, text, font, Color32::WHITE);
    };
    let top_right = rect.right_top() + vec2(-7.0, 6.0);
    if photo.is_video {
        shadow_text(top_right - vec2(14.0, 0.0), Align2::RIGHT_TOP, &dates::duration(photo.duration_ms));
        play_icon(painter, top_right + vec2(-5.0, 8.0), 5.0);
    } else if photo.live_video.is_some() {
        shadow_text(top_right, Align2::RIGHT_TOP, "LIVE");
    } else if photo.is_panorama {
        shadow_text(top_right, Align2::RIGHT_TOP, "360°");
    }
    if photo.is_favorite {
        heart_icon(painter, rect.left_bottom() + vec2(15.0, -15.0), 7.0);
    }
    if photo.stack_count > 1 {
        let text = format!("+{}", photo.stack_count - 1);
        let below = if photo.is_video || photo.live_video.is_some() { 20.0 } else { 0.0 };
        shadow_text(top_right + vec2(0.0, below), Align2::RIGHT_TOP, &text);
    }
}

/// Symbole selbst gezeichnet, weil sie in der Schrift fehlen können.
pub fn play_icon(painter: &Painter, center: Pos2, r: f32) {
    let points =
        |o: Vec2| vec![center + o + vec2(-r, -r), center + o + vec2(r, 0.0), center + o + vec2(-r, r)];
    painter.add(Shape::convex_polygon(
        points(Vec2::splat(1.0)),
        Color32::from_black_alpha(160),
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(points(Vec2::ZERO), Color32::WHITE, Stroke::NONE));
}

fn heart_icon(painter: &Painter, center: Pos2, r: f32) {
    for (c, color) in [(center + Vec2::splat(1.0), Color32::from_black_alpha(160)), (center, Color32::WHITE)]
    {
        let half = r * 0.5;
        painter.circle_filled(c + vec2(-half, -half * 0.6), half * 1.12, color);
        painter.circle_filled(c + vec2(half, -half * 0.6), half * 1.12, color);
        let tip = vec![
            c + vec2(-r * 0.97, -r * 0.02),
            c + vec2(0.0, -r * 0.4),
            c + vec2(r * 0.97, -r * 0.02),
            c + vec2(0.0, r),
        ];
        painter.add(Shape::convex_polygon(tip, color, Stroke::NONE));
    }
}
