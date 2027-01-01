//! Farben, Schrift und Symbole der Immich-Weboberfläche.

use std::sync::Arc;

use eframe::egui::epaint::text::VariationCoords;
use eframe::egui::{
    self, Align2, Color32, Context, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId,
    Image, Painter, Pos2, Rect, Response, RichText, Role, Sense, Stroke, TextureHandle, Ui, Vec2, WidgetInfo,
    vec2,
};
use immich_api::types::User;

use crate::images::{Images, Key};

/// Zeichen aus der Symbolschrift „Material Design Icons“.
pub mod icon {
    pub const PHOTOS: char = '\u{F02EF}';
    pub const PHOTOS_ON: char = '\u{F02F9}';
    pub const SEARCH: char = '\u{F0349}';
    pub const MAP: char = '\u{F0982}';
    pub const MAP_ON: char = '\u{F034D}';
    pub const PERSON: char = '\u{F0013}';
    pub const PERSON_ON: char = '\u{F0004}';
    pub const SHARING: char = '\u{F000F}';
    pub const SHARING_ON: char = '\u{F000E}';
    pub const HEART: char = '\u{F02D5}';
    pub const HEART_ON: char = '\u{F02D1}';
    pub const ALBUM: char = '\u{F02EA}';
    pub const TOOLS: char = '\u{F09AD}';
    pub const TOOLS_ON: char = '\u{F09AC}';
    pub const ARCHIVE: char = '\u{F125A}';
    pub const ARCHIVE_ON: char = '\u{F1259}';
    pub const UNARCHIVE: char = '\u{F125C}';
    pub const LOCK: char = '\u{F0341}';
    pub const LOCK_ON: char = '\u{F033E}';
    pub const UNLOCK: char = '\u{F0FC7}';
    pub const TRASH: char = '\u{F0A7A}';
    pub const TRASH_ON: char = '\u{F0A79}';
    pub const UPLOAD: char = '\u{F011D}';
    pub const SUN: char = '\u{F0599}';
    pub const MOON: char = '\u{F0594}';
    pub const BELL: char = '\u{F009C}';
    pub const BELL_ON: char = '\u{F116B}';
    pub const SETTINGS: char = '\u{F0493}';
    pub const WRENCH: char = '\u{F05B7}';
    pub const LOGOUT: char = '\u{F0343}';
    pub const PENCIL: char = '\u{F03EB}';
    pub const PLUS: char = '\u{F0415}';
    pub const CLOSE: char = '\u{F0156}';
    pub const CHECK_CIRCLE: char = '\u{F05E0}';
    pub const DOWNLOAD: char = '\u{F0120}';
    pub const DELETE: char = '\u{F09E7}';
    pub const DELETE_FOREVER: char = '\u{F0B89}';
    pub const RESTORE: char = '\u{F0819}';
    pub const RIGHT: char = '\u{F0142}';
    pub const BACK: char = '\u{F004D}';
    pub const CLOUD_OFF: char = '\u{F0164}';
    pub const CLOUD_OK: char = '\u{F12CC}';
    pub const DUPLICATES: char = '\u{F0191}';
    pub const LARGE: char = '\u{F0C8E}';
    pub const PLAY: char = '\u{F040A}';
    pub const PAUSE: char = '\u{F03E4}';
    pub const INFO: char = '\u{F02FD}';
    pub const SELECT_ALL: char = '\u{F0486}';
    pub const COVER: char = '\u{F087C}';
    pub const GPS: char = '\u{F01A4}';
    pub const WORKFLOWS: char = '\u{F11EF}';
    pub const FULLSCREEN: char = '\u{F0293}';
    pub const IMAGE_EDIT: char = '\u{F11E4}';
    pub const TURN_LEFT: char = '\u{F0465}';
    pub const TURN_RIGHT: char = '\u{F0467}';
    pub const FLIP_X: char = '\u{F10E7}';
    pub const FLIP_Y: char = '\u{F10E8}';
    pub const TAG: char = '\u{F04FC}';
    pub const TAGS: char = '\u{F12F7}';
    pub const FOLDER: char = '\u{F0256}';
    pub const FOLDER_ON: char = '\u{F024B}';
    pub const COMMENT: char = '\u{F0182}';
    pub const LIKE: char = '\u{F0514}';
    pub const LIKE_ON: char = '\u{F0513}';
    pub const LINK: char = '\u{F0339}';
    pub const SHARE: char = '\u{F1514}';
    pub const SLIDESHOW: char = '\u{F040B}';
    pub const COPY: char = '\u{F018F}';
    pub const STAR: char = '\u{F04D2}';
    pub const STAR_ON: char = '\u{F04CE}';
    pub const PLACE: char = '\u{F07D9}';
    pub const MEMORIES: char = '\u{F02DA}';
    pub const USER_EDIT: char = '\u{F0FFB}';
    pub const DOWN: char = '\u{F0140}';
    pub const UP: char = '\u{F0143}';
    pub const LEFT: char = '\u{F0141}';
    pub const REFRESH: char = '\u{F0450}';
    pub const CHECK: char = '\u{F012C}';
    pub const BOOKMARK: char = '\u{F00C3}';
    pub const BOOKMARK_ON: char = '\u{F00C0}';
    pub const SEND: char = '\u{F048A}';
    pub const MORE: char = '\u{F01D9}';
    pub const LIBRARY: char = '\u{F0BA9}';
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub primary: Color32,
    pub on_primary: Color32,
    pub bg: Color32,
    pub fg: Color32,
    pub muted: Color32,
    /// Beim Überfahren mit der Maus.
    pub hover: Color32,
    /// Aktiver Eintrag in der Seitenleiste.
    pub active: Color32,
    /// Hintergrund ausgewählter Fotos.
    pub chosen: Color32,
    pub card: Color32,
    pub border: Color32,
    pub field: Color32,
    pub warn_bg: Color32,
    pub warn: Color32,
    pub danger: Color32,
    pub ok: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const DARK: Colors = Colors {
    primary: rgb(0xaccbfa),
    on_primary: rgb(0x000000),
    bg: rgb(0x000000),
    fg: rgb(0xe5e7eb),
    muted: rgb(0xa3a3a3),
    hover: rgb(0x191a1f),
    active: rgb(0x111419),
    chosen: rgb(0x2b3646),
    card: rgb(0x171717),
    border: rgb(0x262626),
    field: rgb(0x212121),
    warn_bg: rgb(0x2b2110),
    warn: rgb(0xf3cf8b),
    danger: rgb(0xf58a86),
    ok: rgb(0x22c55e),
};

const LIGHT: Colors = Colors {
    primary: rgb(0x4250af),
    on_primary: rgb(0xffffff),
    bg: rgb(0xffffff),
    fg: rgb(0x2b2b2b),
    muted: rgb(0x6b7280),
    hover: rgb(0xf3f4f6),
    active: rgb(0xecedf7),
    chosen: rgb(0xc9cee9),
    card: rgb(0xf5f5f5),
    border: rgb(0xe0e0e0),
    field: rgb(0xe5e7eb),
    warn_bg: rgb(0xfdf3dd),
    warn: rgb(0x7a5200),
    danger: rgb(0xd92d20),
    ok: rgb(0x22c55e),
};

pub fn colors(dark: bool) -> Colors {
    if dark { DARK } else { LIGHT }
}

pub fn of(ui: &Ui) -> Colors {
    colors(ui.visuals().dark_mode)
}

fn family(name: &str) -> FontFamily {
    FontFamily::Name(name.into())
}

/// Halbfette Schrift für Überschriften und Menüpunkte.
pub fn medium(size: f32) -> FontId {
    FontId::new(size, family("halbfett"))
}

/// Schrift mit den Symbolen, für Menüs.
pub fn symbols(size: f32) -> FontId {
    FontId::new(size, family("symbole"))
}

/// Fenster über der App mit genug Rand.
pub fn modal(ctx: &Context, id: egui::Id) -> egui::Modal {
    let style = ctx.global_style();
    egui::Modal::new(id).frame(egui::Frame::popup(&style).inner_margin(20.0).corner_radius(18.0))
}

/// „Mehr“-Menü, das wie ein Symbol-Knopf aussieht.
pub fn more_menu(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        let sign = RichText::new(icon::MORE).font(symbols(22.0));
        ui.menu_button(sign, add).response.on_hover_text("Mehr");
    });
}

pub fn paint_icon(painter: &Painter, center: Pos2, icon: char, size: f32, color: Color32) {
    painter.text(center, Align2::CENTER_CENTER, icon, FontId::new(size, family("symbole")), color);
}

pub fn install(ctx: &Context) {
    let google: &'static [u8] = include_bytes!("../assets/GoogleSans.ttf");
    let weight = |w: f32| {
        let mut font = FontData::from_static(google);
        font.tweak.scale = 1.06;
        font.tweak.coords = VariationCoords::new([(b"wght", w)]);
        Arc::new(font)
    };
    let icons = FontData::from_static(include_bytes!("../assets/materialdesignicons-webfont.ttf"));
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("google".into(), weight(410.0));
    fonts.font_data.insert("google-halbfett".into(), weight(530.0));
    fonts.font_data.insert("symbole".into(), Arc::new(icons));
    let normal = fonts.families.entry(FontFamily::Proportional).or_default();
    let fallback = normal.clone();
    normal.insert(0, "google".into());
    let mut bold = vec!["google-halbfett".to_owned()];
    bold.extend(fallback);
    fonts.families.insert(family("halbfett"), bold);
    fonts.families.insert(family("symbole"), vec!["symbole".into()]);
    ctx.set_fonts(fonts);

    for (theme, c) in [(egui::Theme::Dark, DARK), (egui::Theme::Light, LIGHT)] {
        ctx.style_mut_of(theme, |s| {
            s.spacing.button_padding = vec2(14.0, 7.0);
            s.spacing.item_spacing = vec2(8.0, 4.0);
            s.spacing.interact_size.y = 30.0;
            let v = &mut s.visuals;
            v.panel_fill = c.bg;
            v.window_fill = if v.dark_mode { c.field } else { c.bg };
            v.window_stroke = Stroke::new(1.0, c.border);
            v.window_corner_radius = CornerRadius::same(20);
            v.menu_corner_radius = CornerRadius::same(12);
            v.extreme_bg_color = if v.dark_mode { rgb(0x2e2e2e) } else { c.field };
            v.faint_bg_color = c.card;
            v.hyperlink_color = c.primary;
            v.selection.bg_fill = if v.dark_mode { rgb(0x3b5275) } else { rgb(0xc3c9ee) };
            v.selection.stroke = Stroke::new(1.0, c.primary);
            v.widgets.noninteractive.fg_stroke.color = c.fg;
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c.border);
            v.widgets.inactive.weak_bg_fill = if v.dark_mode { rgb(0x333333) } else { rgb(0xeceef2) };
            for w in [
                &mut v.widgets.noninteractive,
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
                &mut v.widgets.open,
            ] {
                w.corner_radius = CornerRadius::same(10);
            }
        });
    }
}

/// Logo mit Schriftzug, passend zu hell oder dunkel.
pub struct Logo {
    dark: TextureHandle,
    light: TextureHandle,
}

impl Logo {
    pub fn new(ctx: &Context) -> Self {
        let load = |name: &str, png: &[u8]| {
            let image = image::load_from_memory(png).expect("eingebautes Logo").into_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
            ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
        };
        Self {
            dark: load("logo-dunkel", include_bytes!("../assets/logo-dunkel.png")),
            light: load("logo-hell", include_bytes!("../assets/logo-hell.png")),
        }
    }

    pub fn paint(&self, ui: &Ui, rect: Rect) {
        let logo = if ui.visuals().dark_mode { &self.dark } else { &self.light };
        let size = logo.resolution_vec2();
        let fit = vec2(rect.height() * size.x / size.y, rect.height());
        Image::new((logo.id(), fit)).paint_at(ui, Rect::from_min_size(rect.min, fit));
    }
}

/// Runder Knopf nur mit Symbol.
pub fn icon_button(ui: &mut Ui, icon: char, label: &str) -> Response {
    let color = of(ui).fg;
    icon_button_colored(ui, icon, label, color)
}

pub fn icon_button_colored(ui: &mut Ui, icon: char, label: &str, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), label));
    if response.hovered() || response.has_focus() {
        ui.painter().circle_filled(rect.center(), 20.0, color.gamma_multiply(0.13));
    }
    paint_icon(ui.painter(), rect.center(), icon, 22.0, color);
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label)
}

/// Knopf mit Symbol und Text, ohne Rahmen.
pub fn text_button(ui: &mut Ui, icon: char, label: &str) -> Response {
    let c = of(ui);
    button(ui, Some(icon), label, c.fg, None)
}

/// Wichtigster Knopf einer Seite.
pub fn primary_button(ui: &mut Ui, label: &str) -> Response {
    let c = of(ui);
    button(ui, None, label, c.on_primary, Some(c.primary))
}

pub fn danger_button(ui: &mut Ui, label: &str) -> Response {
    let c = of(ui);
    button(ui, None, label, c.on_primary, Some(c.danger))
}

pub fn button(
    ui: &mut Ui,
    icon: Option<char>,
    label: &str,
    color: Color32,
    fill: Option<Color32>,
) -> Response {
    let text = ui.painter().layout_no_wrap(label.to_owned(), medium(14.0), color);
    let space = if icon.is_some() { 28.0 } else { 0.0 };
    let size = vec2(text.size().x + space + 28.0, 38.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), label));
    let hover = response.hovered() || response.has_focus();
    let back = match fill {
        Some(fill) if hover => fill.gamma_multiply(0.85),
        Some(fill) => fill,
        None if hover => color.gamma_multiply(0.1),
        None => Color32::TRANSPARENT,
    };
    ui.painter().rect_filled(rect, 12.0, back);
    if let Some(icon) = icon {
        paint_icon(ui.painter(), rect.left_center() + vec2(24.0, 0.0), icon, 19.0, color);
    }
    let pos = rect.left_center() + vec2(14.0 + space, -text.size().y / 2.0);
    ui.painter().galley(pos, text, color);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Rundes Profilbild; ohne Bild der Anfangsbuchstabe auf der Farbe des Kontos.
pub fn avatar(ui: &Ui, images: &mut Images, user: &User, rect: Rect) {
    let c = of(ui);
    let radius = rect.width() / 2.0;
    let texture = if user.profile_image_path.as_deref().is_some_and(|p| !p.is_empty()) {
        Some(Key::avatar(user))
    } else {
        None
    };
    if let Some(key) = texture
        && let Some(t) = images.get(key)
    {
        let uv = crate::places::square(images.resolution(key));
        Image::new((t, rect.size()))
            .uv(uv)
            .corner_radius(CornerRadius::same(radius as u8))
            .paint_at(ui, rect);
        return;
    }
    let color = match user.avatar_color.as_str() {
        "pink" => rgb(0xf472b6),
        "red" => rgb(0xef4444),
        "yellow" => rgb(0xeab308),
        "blue" => rgb(0x3b82f6),
        "green" => rgb(0x16a34a),
        "purple" => rgb(0x9333ea),
        "orange" => rgb(0xea580c),
        "gray" => rgb(0x4b5563),
        "amber" => rgb(0xd97706),
        _ => c.primary,
    };
    ui.painter().circle_filled(rect.center(), radius, color);
    let letter = user.label().chars().next().unwrap_or('?').to_uppercase().to_string();
    let on = if color == c.primary { c.on_primary } else { Color32::WHITE };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, letter, medium(radius * 0.9), on);
}

/// Bytes wie in der Weboberfläche, z. B. `267,1 GiB`.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let (mut value, mut unit) = (n as f64, 0);
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    let digits = usize::from(unit > 0 && (value * 10.0).round() % 10.0 != 0.0);
    format!("{value:.digits$} {}", UNITS[unit]).replace('.', ",")
}

#[cfg(test)]
mod tests {
    #[test]
    fn bytes_look_like_the_web() {
        assert_eq!(super::bytes(0), "0 B");
        assert_eq!(super::bytes(1536), "1,5 KiB");
        assert_eq!(super::bytes(286_796_440_371), "267,1 GiB");
        assert_eq!(super::bytes(2 << 30), "2 GiB");
    }
}
