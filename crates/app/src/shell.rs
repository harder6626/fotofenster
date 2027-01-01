//! Rahmen wie in der Weboberfläche: Kopfzeile, Seitenleiste, Konto-Fenster.

use eframe::egui::{
    self, Align, Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Frame, Id, Key as Kbd, Layout,
    Margin, Order, Panel, Rect, RichText, Role, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, Vec2,
    WidgetInfo, pos2, vec2,
};
use immich_api::types::{Notification, Preferences, Search, User};

use crate::backend::Live;
use crate::images::Images;
use crate::theme::{self, Logo, icon};

pub const HEADER: f32 = 76.0;
const SIDEBAR: f32 = 256.0;
const NARROW: f32 = 72.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Photos,
    Explore,
    Map,
    People,
    Sharing,
    Favorites,
    Albums,
    Utilities,
    Archive,
    Locked,
    Trash,
    Recent,
    Search,
    Settings,
    Admin,
    Duplicates,
    Geo,
    Workflows,
    Links,
    Tags,
    Folders,
    Memories,
    Users,
    Libraries,
    ServerSettings,
    Maintenance,
    Backups,
}

impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Self::Photos => "Fotos",
            Self::Explore => "Erkunden",
            Self::Map => "Karte",
            Self::People => "Personen",
            Self::Sharing => "Geteiltes",
            Self::Favorites => "Favoriten",
            Self::Albums => "Alben",
            Self::Utilities => "Werkzeuge",
            Self::Archive => "Archiv",
            Self::Locked => "Gesperrter Ordner",
            Self::Trash => "Papierkorb",
            Self::Recent => "Kürzlich hinzugefügt",
            Self::Search => "Suche",
            Self::Settings => "Kontoeinstellungen",
            Self::Admin => "Verwaltung",
            Self::Duplicates => "Duplikate",
            Self::Geo => "Standorte verwalten",
            Self::Workflows => "Workflows",
            Self::Links => "Geteilte Links",
            Self::Tags => "Tags",
            Self::Folders => "Ordner",
            Self::Memories => "Erinnerungen",
            Self::Users => "Benutzer",
            Self::Libraries => "Externe Bibliotheken",
            Self::ServerSettings => "Server-Einstellungen",
            Self::Maintenance => "Wartung",
            Self::Backups => "Sicherungen",
        }
    }

    /// Übergeordnete Seite für den Zurück-Knopf.
    pub fn parent(self) -> Option<Self> {
        match self {
            Self::Duplicates | Self::Geo | Self::Workflows => Some(Self::Utilities),
            Self::Users | Self::Libraries | Self::ServerSettings | Self::Maintenance | Self::Backups => {
                Some(Self::Admin)
            }
            _ => None,
        }
    }

    /// Symbol normal und wenn die Seite offen ist.
    fn icons(self) -> (char, char) {
        match self {
            Self::Photos => (icon::PHOTOS, icon::PHOTOS_ON),
            Self::Map => (icon::MAP, icon::MAP_ON),
            Self::People => (icon::PERSON, icon::PERSON_ON),
            Self::Sharing => (icon::SHARING, icon::SHARING_ON),
            Self::Favorites => (icon::HEART, icon::HEART_ON),
            Self::Albums => (icon::ALBUM, icon::ALBUM),
            Self::Utilities => (icon::TOOLS, icon::TOOLS_ON),
            Self::Archive => (icon::ARCHIVE, icon::ARCHIVE_ON),
            Self::Locked => (icon::LOCK, icon::LOCK_ON),
            Self::Trash => (icon::TRASH, icon::TRASH_ON),
            Self::Links => (icon::LINK, icon::LINK),
            Self::Tags => (icon::TAG, icon::TAGS),
            Self::Folders => (icon::FOLDER, icon::FOLDER_ON),
            Self::Memories | Self::Recent => (icon::MEMORIES, icon::MEMORIES),
            _ => (icon::SEARCH, icon::SEARCH),
        }
    }
}

/// Was der Nutzer im Rahmen angeklickt hat.
pub enum Do {
    Go(Page),
    Search(Search),
    Upload,
    Theme,
    Logout,
    Picture,
    Notifications,
    ReadNotifications,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    Smart,
    FileName,
    Description,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panels {
    Account,
    Bell,
}

pub struct Shell {
    logo: Logo,
    pub search: String,
    mode: Mode,
    open: Option<Panels>,
}

/// Daten für den Rahmen.
pub struct Info<'a> {
    pub me: Option<&'a User>,
    pub prefs: &'a Preferences,
    pub live: &'a Live,
    pub notifications: &'a [Notification],
    pub page: Page,
}

impl Shell {
    pub fn new(ctx: &Context) -> Self {
        Self { logo: Logo::new(ctx), search: String::new(), mode: Mode::default(), open: None }
    }

    pub fn close_panels(&mut self) {
        self.open = None;
    }

    pub fn header(&mut self, ui: &mut Ui, images: &mut Images, info: &Info) -> Option<Do> {
        let mut out = None;
        let c = theme::of(ui);
        let bar = Frame::new().fill(c.bg);
        Panel::top("kopf").frame(bar).exact_size(HEADER).show_separator_line(true).show(ui, |ui| {
            let area = ui.max_rect();
            let narrow = area.width() < 850.0;
            let left = if narrow { 16.0 } else { SIDEBAR };
            if !narrow {
                let logo = Rect::from_min_size(area.left_center() + vec2(18.0, -24.0), vec2(190.0, 48.0));
                self.logo.paint(ui, logo);
                if ui.interact(logo, Id::unique("logo"), Sense::click()).clicked() {
                    out = Some(Do::Go(Page::Photos));
                }
            }
            let inner = Rect::from_min_max(area.min + vec2(left, 0.0), area.max - vec2(24.0, 0.0));
            let layout = Layout::right_to_left(Align::Center);
            ui.scope_builder(UiBuilder::new().max_rect(inner).layout(layout), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let size = Vec2::splat(42.0);
                let (rect, button) = ui.allocate_exact_size(size, Sense::click());
                button.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Konto"));
                if let Some(me) = info.me {
                    theme::avatar(ui, images, me, rect.shrink(2.0));
                }
                ui.painter().circle_stroke(rect.center(), 20.0, Stroke::new(2.0, c.primary));
                if button.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.toggle(Panels::Account);
                }
                let unread = info.notifications.len();
                let (bell, color) = if unread > 0 { (icon::BELL_ON, c.primary) } else { (icon::BELL, c.fg) };
                if theme::icon_button_colored(ui, bell, "Benachrichtigungen", color).clicked() {
                    self.toggle(Panels::Bell);
                    out = Some(Do::Notifications);
                }
                let sun = if ui.visuals().dark_mode { icon::SUN } else { icon::MOON };
                if theme::icon_button(ui, sun, "Hell / Dunkel").clicked() {
                    out = Some(Do::Theme);
                }
                if info.page != Page::Locked {
                    let clicked = if narrow {
                        theme::icon_button(ui, icon::UPLOAD, "Hochladen").clicked()
                    } else {
                        theme::text_button(ui, icon::UPLOAD, "Hochladen").clicked()
                    };
                    if clicked {
                        out = Some(Do::Upload);
                    }
                }
                ui.add_space(10.0);
                if let Some(search) = self.search_bar(ui) {
                    out = Some(Do::Search(search));
                }
            });
        });
        self.panels(ui, images, info).or(out)
    }

    fn toggle(&mut self, panel: Panels) {
        self.open = if self.open == Some(panel) { None } else { Some(panel) };
    }

    fn search_bar(&mut self, ui: &mut Ui) -> Option<Search> {
        let c = theme::of(ui);
        let width = ui.available_width().min(1024.0);
        let space = ui.available_width() - width;
        ui.add_space(space);
        let (rect, _) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
        ui.painter().rect_filled(rect, 24.0, c.field);
        let inner = rect.shrink2(vec2(6.0, 4.0));
        let mut go = false;
        ui.scope_builder(
            UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(Align::Center)),
            |ui| {
                let modes = [
                    (Mode::Smart, "Bildinhalt"),
                    (Mode::FileName, "Dateiname"),
                    (Mode::Description, "Beschreibung"),
                ];
                let now = modes.iter().find(|m| m.0 == self.mode).map_or("", |m| m.1);
                ui.menu_button(RichText::new(now).size(13.0).color(c.muted), |ui| {
                    for (mode, text) in modes {
                        if ui.selectable_label(self.mode == mode, text).clicked() {
                            self.mode = mode;
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text("Wonach gesucht wird");
                if !self.search.is_empty() && theme::icon_button(ui, icon::CLOSE, "Leeren").clicked() {
                    self.search.clear();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    go = theme::icon_button(ui, icon::SEARCH, "Suchen").clicked();
                    let field = TextEdit::singleline(&mut self.search)
                        .id(Id::unique("suche"))
                        .frame(Frame::NONE)
                        .hint_text("Durchsuche deine Fotos")
                        .font(FontId::proportional(15.0))
                        .align(Align2::LEFT_CENTER)
                        .desired_width(f32::INFINITY);
                    let response = ui.add(field);
                    go |= response.lost_focus() && ui.input(|i| i.key_pressed(Kbd::Enter));
                });
            },
        );
        let text = self.search.trim();
        (go && !text.is_empty()).then(|| match self.mode {
            Mode::Smart => Search::Smart(text.to_owned()),
            Mode::FileName => Search::FileName(text.to_owned()),
            Mode::Description => Search::Description(text.to_owned()),
        })
    }

    pub fn sidebar(&self, ui: &mut Ui, info: &Info) -> Option<Do> {
        let mut out = None;
        let c = theme::of(ui);
        let narrow = ui.available_width() < 850.0;
        let width = if narrow { NARROW } else { SIDEBAR };
        let panel = Panel::left("seiten").frame(Frame::new().fill(c.bg)).resizable(false).exact_size(width);
        panel.show_separator_line(false).show(ui, |ui| {
            if !narrow {
                let foot = Panel::bottom("fuss").frame(Frame::new().inner_margin(Margin {
                    left: 16,
                    right: 24,
                    top: 8,
                    bottom: 22,
                }));
                foot.show_separator_line(false).show(ui, |ui| {
                    if let Some(action) = footer(ui, info) {
                        out = Some(action);
                    }
                });
            }
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.add_space(if narrow { 12.0 } else { 28.0 });
                let mut first = vec![Page::Photos, Page::Explore, Page::Map];
                // Wie im Web eingestellt (Kontoeinstellungen → Funktionen).
                if info.prefs.people.sidebar_web {
                    first.push(Page::People);
                }
                if info.prefs.shared_links.enabled && info.prefs.shared_links.sidebar_web {
                    first.push(Page::Links);
                }
                first.push(Page::Sharing);
                for page in first {
                    if item(ui, page, info.page, narrow) {
                        out = Some(Do::Go(page));
                    }
                }
                if narrow {
                    ui.separator();
                } else {
                    let (rect, _) = ui.allocate_exact_size(vec2(200.0, 52.0), Sense::hover());
                    let pos = rect.left_center() + vec2(24.0, 0.0);
                    let font = FontId::proportional(12.5);
                    ui.painter().text(pos, Align2::LEFT_CENTER, "Bibliothek", font, c.fg);
                }
                let p = info.prefs;
                let mut library = vec![Page::Favorites, Page::Albums];
                for (on, page) in [
                    (p.tags.enabled && p.tags.sidebar_web, Page::Tags),
                    (p.folders.enabled && p.folders.sidebar_web, Page::Folders),
                    (p.memories.enabled && p.memories.sidebar_web, Page::Memories),
                    (p.recently_added.sidebar_web, Page::Recent),
                ] {
                    if on {
                        library.push(page);
                    }
                }
                library.extend([Page::Utilities, Page::Archive, Page::Locked, Page::Trash]);
                for page in library {
                    if item(ui, page, info.page, narrow) {
                        out = Some(Do::Go(page));
                    }
                }
            });
        });
        out
    }

    fn panels(&mut self, ui: &Ui, images: &mut Images, info: &Info) -> Option<Do> {
        let open = self.open?;
        let ctx = ui.ctx().clone();
        let mut out = None;
        let c = theme::of(ui);
        let response = egui::Area::new(Id::unique("kopf-fenster"))
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_TOP, vec2(-24.0, HEADER))
            .show(&ctx, |ui| {
                let frame = Frame::new().fill(c.field).stroke(Stroke::new(1.0, c.border)).corner_radius(24);
                frame.shadow(ui.visuals().popup_shadow).show(ui, |ui| {
                    ui.set_width(360.0);
                    out = match open {
                        Panels::Account => account(ui, images, info),
                        Panels::Bell => bell(ui, info.notifications),
                    };
                });
            })
            .response;
        // Klick daneben oder Esc schließt; die Knöpfe in der Kopfzeile schalten selbst um.
        let outside = ctx.input(|i| {
            i.key_pressed(Kbd::Escape)
                || i.pointer.any_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| p.y > HEADER && !response.rect.contains(p))
        });
        if outside || out.is_some() {
            self.open = None;
        }
        out
    }
}

fn item(ui: &mut Ui, page: Page, current: Page, narrow: bool) -> bool {
    let c = theme::of(ui);
    let active = page == current || current.parent() == Some(page);
    let width = ui.available_width() - if narrow { 0.0 } else { 24.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 44.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, active, page.title()));
    let round = CornerRadius { nw: 0, sw: 0, ne: 22, se: 22 };
    if active || response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, round, if active { c.active } else { c.hover });
    }
    let color = if active || response.hovered() { c.primary } else { c.fg };
    let (off, on) = page.icons();
    let x = if narrow { rect.center().x } else { rect.left() + 31.0 };
    let sign = if active { on } else { off };
    theme::paint_icon(ui.painter(), pos2(x, rect.center().y), sign, 22.0, color);
    if narrow {
        return response.on_hover_text(page.title()).clicked();
    }
    let pos = pos2(rect.left() + 58.0, rect.center().y);
    ui.painter().text(pos, Align2::LEFT_CENTER, page.title(), theme::medium(14.0), color);
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// Speicherplatz, Sicherung und Server-Status.
fn footer(ui: &mut Ui, info: &Info) -> Option<Do> {
    let c = theme::of(ui);
    let mut out = None;
    let admin = info.me.is_some_and(|m| m.is_admin);
    Frame::new()
        .fill(c.card)
        .corner_radius(CornerRadius { nw: 10, ne: 10, sw: 0, se: 0 })
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Speicherplatz").font(theme::medium(14.0)));
            ui.add_space(3.0);
            // Wie im Web: mit Kontingent zählt das Konto, sonst bei Administratoren die Festplatte.
            let used = info.me.and_then(|m| m.quota_usage_in_bytes).unwrap_or(0);
            let (used, size) = match (info.me.and_then(|m| m.quota_size_in_bytes), &info.live.storage) {
                (Some(size), _) => (Some(used), Some(size)),
                (None, Some(s)) if admin => (Some(s.disk_use_raw), Some(s.disk_size_raw)),
                (None, None) if admin => (None, None),
                _ => (info.me.map(|_| used), None),
            };
            let text = match (used, size) {
                (Some(u), Some(s)) => format!("{} von {} verwendet", theme::bytes(u), theme::bytes(s)),
                (Some(u), None) => format!("{} verwendet", theme::bytes(u)),
                _ => "Lädt …".to_owned(),
            };
            ui.label(RichText::new(text).size(12.5).color(c.muted));
            if let (Some(used), Some(size)) = (used, size) {
                ui.add_space(6.0);
                let part = (used as f64 / size.max(1) as f64).clamp(0.0, 1.0) as f32;
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
                ui.painter().rect_filled(rect, 3.0, c.border);
                let color = match part {
                    0.95.. => c.danger,
                    0.8.. => c.warn,
                    _ => c.primary,
                };
                let full = Rect::from_min_size(rect.min, vec2(rect.width() * part, rect.height()));
                ui.painter().rect_filled(full, 3.0, color);
            }
        });
    if let (true, Some(configured)) = (admin, info.live.backup) {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(-4.0);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
        let low = CornerRadius { nw: 0, ne: 0, sw: 10, se: 10 };
        let (back, color, sign, text, more) = if configured {
            (c.card, c.fg, icon::CLOUD_OK, "Sicherung eingerichtet", "")
        } else {
            (c.warn_bg, c.warn, icon::CLOUD_OFF, "Nicht gesichert", "Einrichten")
        };
        ui.painter().rect_filled(rect, low, back);
        theme::paint_icon(ui.painter(), rect.left_center() + vec2(20.0, 0.0), sign, 18.0, color);
        let font = FontId::proportional(12.0);
        let at = rect.left_center() + vec2(36.0, 0.0);
        ui.painter().text(at, Align2::LEFT_CENTER, text, font.clone(), color);
        let end = rect.right_center() - vec2(20.0, 0.0);
        ui.painter().text(end, Align2::RIGHT_CENTER, more, font, c.primary);
        theme::paint_icon(ui.painter(), rect.right_center() - vec2(11.0, 0.0), icon::RIGHT, 16.0, c.primary);
        let response = response.on_hover_cursor(CursorIcon::PointingHand);
        if response.clicked() {
            out = Some(Do::Go(Page::Backups));
        }
    }
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
        let (color, text) = if info.live.online {
            (c.ok, RichText::new("Server online"))
        } else {
            (c.danger, RichText::new("Server offline").color(c.danger))
        };
        ui.painter().circle_filled(dot.center(), 3.5, color);
        ui.label(text.size(13.5));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let version = info.live.version.as_deref().filter(|_| info.live.online);
            ui.label(RichText::new(version.unwrap_or("Unbekannt")).size(13.5));
        });
    });
    out
}

fn account(ui: &mut Ui, images: &mut Images, info: &Info) -> Option<Do> {
    let c = theme::of(ui);
    let mut out = None;
    let back = if ui.visuals().dark_mode { Color32::from_rgb(0x2b, 0x2f, 0x36) } else { c.bg };
    let me = info.me?;
    ui.add_space(16.0);
    let top = Frame::new()
        .fill(back)
        .corner_radius(CornerRadius { nw: 20, ne: 20, sw: 0, se: 0 })
        .inner_margin(16)
        .outer_margin(Margin::symmetric(16, 0));
    top.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.vertical_centered(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
            theme::avatar(ui, images, me, rect);
            let pen = Rect::from_center_size(rect.right_bottom() - vec2(8.0, 8.0), Vec2::splat(24.0));
            ui.painter().circle_filled(pen.center(), 12.0, c.primary);
            theme::paint_icon(ui.painter(), pen.center(), icon::PENCIL, 14.0, c.on_primary);
            let edit = ui.interact(pen, Id::unique("profilbild"), Sense::click());
            if edit.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Profilbild ändern").clicked() {
                out = Some(Do::Picture);
            }
            ui.add_space(8.0);
            ui.label(RichText::new(me.label()).font(theme::medium(18.0)).color(c.primary));
            ui.label(RichText::new(&me.email).color(c.muted));
            ui.add_space(10.0);
            if pill(ui, icon::SETTINGS, "Kontoeinstellungen") {
                out = Some(Do::Go(Page::Settings));
            }
            if me.is_admin && pill(ui, icon::WRENCH, "Verwaltung") {
                out = Some(Do::Go(Page::Admin));
            }
        });
    });
    let size = vec2(ui.available_width() - 32.0, 46.0);
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Abmelden"));
        let fill = if response.hovered() { c.hover } else { back };
        ui.painter().rect_filled(rect, CornerRadius { nw: 0, ne: 0, sw: 20, se: 20 }, fill);
        let text = ui.painter().layout_no_wrap("Abmelden".into(), theme::medium(14.0), c.fg);
        let start = rect.center().x - (text.size().x + 26.0) / 2.0;
        theme::paint_icon(ui.painter(), pos2(start + 9.0, rect.center().y), icon::LOGOUT, 19.0, c.fg);
        ui.painter().galley(pos2(start + 26.0, rect.center().y - text.size().y / 2.0), text, c.fg);
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            out = Some(Do::Logout);
        }
    });
    ui.add_space(16.0);
    out
}

/// Runder Knopf mit Rand im Konto-Fenster.
fn pill(ui: &mut Ui, sign: char, text: &str) -> bool {
    let c = theme::of(ui);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), theme::medium(13.0), c.fg);
    let (rect, response) = ui.allocate_exact_size(vec2(210.0, 34.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    let fill = if response.hovered() { c.chosen } else { c.fg.gamma_multiply(0.1) };
    ui.painter().rect_filled(rect, 17.0, fill);
    let start = rect.center().x - (galley.size().x + 24.0) / 2.0;
    theme::paint_icon(ui.painter(), pos2(start + 8.0, rect.center().y), sign, 17.0, c.fg);
    ui.painter().galley(pos2(start + 24.0, rect.center().y - galley.size().y / 2.0), galley, c.fg);
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn bell(ui: &mut Ui, list: &[Notification]) -> Option<Do> {
    let c = theme::of(ui);
    let mut out = None;
    Frame::new().inner_margin(18).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Benachrichtigungen").font(theme::medium(16.0)));
        ui.add_space(6.0);
        if list.is_empty() {
            ui.label(RichText::new("Nichts Neues.").color(c.muted));
            return;
        }
        ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for n in list {
                ui.add_space(6.0);
                ui.label(RichText::new(&n.title).font(theme::medium(14.0)));
                if let Some(text) = &n.description {
                    ui.label(text);
                }
                let date = crate::dates::parse(&n.created_at).map(crate::dates::full).unwrap_or_default();
                ui.label(RichText::new(date).small().color(c.muted));
            }
        });
        ui.add_space(8.0);
        if ui.button("Alle als gelesen markieren").clicked() {
            out = Some(Do::ReadNotifications);
        }
    });
    out
}
