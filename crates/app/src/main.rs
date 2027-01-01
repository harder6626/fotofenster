//! Fotofenster für Immich – schnelle native App für Immich.

mod account;
mod admin;
mod autostart;
mod backend;
mod backups;
mod config;
mod dates;
#[cfg(feature = "devtools")]
mod dev;
mod edit;
mod editor;
mod images;
mod info;
mod layout;
mod library;
mod login;
mod menu;
mod pages;
mod people;
mod places;
mod shell;
mod slideshow;
mod social;
mod store;
mod sync;
mod theme;
mod timeline;
mod tools;
mod upload;
mod video;
mod view;
mod viewer;
#[cfg(test)]
mod web_tests;
mod workflows;

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, CentralPanel, ColorImage, Frame, Layout, Margin, Panel, RichText, ViewportCommand, vec2,
};
use immich_api::types::{Person, Scope, Search};
use immich_cache::{Cache, Month, Photo};
use rayon::prelude::*;
use uuid::Uuid;

use backend::{AssetEdit, Backend, Msg};
use config::Config;
use images::{Images, Key, Kind};
use info::Info;
use login::Login;
use menu::Command;
use pages::{AlbumPicker, Data, Picked, Pin};
use people::{Dialog, Edit, Outcome, PeopleView};
use places::Places;
use serde_json::{Value, json};
use shell::{Do, Page, Shell};
use store::{Call, Json, Store};
use theme::icon;
use timeline::Timeline;
use upload::Uploads;
use view::{Cx, View, Window};
use viewer::{Action, More, Viewer};

/// So viele Vorschaubilder werden schon vor dem Fenster dekodiert.
const PREWARM: usize = 60;
const ROW_HEIGHTS: std::ops::RangeInclusive<f32> = 80.0..=480.0;

type Error = Box<dyn std::error::Error + Send + Sync>;

/// Alles, was beim Start parallel zum Öffnen des Fensters vorbereitet wird.
struct Prewarm {
    cache: Arc<Cache>,
    months: Vec<Month>,
    first: Vec<(String, Arc<Vec<Photo>>)>,
    images: Vec<(Key, ColorImage)>,
}

fn prewarm(logged_in: bool) -> Result<Prewarm, immich_cache::Error> {
    let cache = Arc::new(Cache::open(&config::cache_dir())?);
    let months = if logged_in { cache.months()? } else { Vec::new() };
    let mut first = Vec::new();
    let mut keys = Vec::new();
    for month in months.iter().filter(|m| m.cached) {
        if keys.len() >= PREWARM {
            break;
        }
        if let Some(photos) = cache.month(&month.key)? {
            keys.extend(photos.iter().take(PREWARM - keys.len()).map(|p| Key::new(p, Kind::Thumb)));
            first.push((month.key.clone(), Arc::new(photos)));
        }
    }
    let images = keys.par_iter().filter_map(|k| Some((*k, images::read_cached(&cache, *k)?))).collect();
    Ok(Prewarm { cache, months, first, images })
}

/// Eine Zeitleiste außer „Fotos“, z. B. einer Person, eines Albums oder der Papierkorb.
struct Detailed {
    title: String,
    person: Option<Uuid>,
    timeline: Timeline,
    /// Gehört direkt zu einem Eintrag der Seitenleiste, also ohne „Zurück“.
    root: bool,
    search: Option<Searching>,
    memory: Option<Value>,
}

struct Searching {
    search: Search,
    /// Nächste Seite; `None` = alles geladen.
    next: Option<u32>,
    busy: bool,
}

/// Fenster mit Rückfrage.
enum Popup {
    Logout,
    DeleteForever(Vec<Photo>),
    EmptyTrash,
    DeleteAlbum(Uuid, String),
    /// Name für ein neues (`None`) oder vorhandenes Album.
    AlbumName(Option<Uuid>, String),
    PickAlbum(Vec<Photo>, AlbumPicker),
}

struct Notice {
    text: String,
    since: Instant,
    action: Option<(&'static str, NoticeAction)>,
}

enum NoticeAction {
    Restore(Vec<Photo>),
    Reveal(std::path::PathBuf),
}

struct App {
    /// Öffnet sich bei der Anmeldung; `None` = nicht möglich.
    autostart: Option<bool>,
    store: Store,
    /// Offene Seite, die keine Zeitleiste und keine Übersicht ist.
    screen: Option<Box<dyn View>>,
    windows: Vec<Window>,
    window_count: u64,
    account: account::Account,
    activity: social::Activity,
    comments_open: bool,
    page: Page,
    shell: Shell,
    data: Data,
    people_view: PeopleView,
    places: Places,
    pin: Pin,
    settings: pages::Settings,
    album_search: String,
    detailed: Option<Detailed>,
    /// Zählt die geöffneten gefilterten Ansichten.
    views: u64,
    dialog: Option<Dialog>,
    popup: Option<Popup>,
    notice: Option<Notice>,
    /// Unterwegs in den Papierkorb, für „Rückgängig“.
    trashing: Vec<Photo>,
    uploads: Uploads,
    admin_loaded: Instant,
    backend: Arc<Backend>,
    inbox: mpsc::Receiver<Msg>,
    config: Config,
    images: Images,
    timeline: Timeline,
    info: Info,
    viewer: Option<Viewer>,
    login: Option<Login>,
    _menu: Option<muda::Menu>,
    #[cfg(feature = "devtools")]
    dev: dev::Script,
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        config: Config,
        warm: JoinHandle<Result<Prewarm, immich_cache::Error>>,
    ) -> Result<Self, Error> {
        let warm = warm.join().map_err(|_| "Start fehlgeschlagen")??;
        let ctx = cc.egui_ctx.clone();
        theme::install(&ctx);
        set_theme(&ctx, config.dark);
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        warm.cache.set_limit(u64::from(config.cache_gb) << 30);
        let shell = Shell::new(&ctx);
        let (backend, inbox) = Backend::new(ctx, warm.cache);
        backend.start_maintenance();

        let mut timeline = Timeline::new(backend.clone(), config.row_height, Scope::All, 0);
        let mut images = Images::new(backend.clone());
        if !warm.months.is_empty() {
            timeline.set_months(warm.months);
        }
        for (key, photos) in warm.first {
            timeline.month_loaded(&key, Some(photos), false, false);
        }
        for (key, image) in warm.images {
            images.finished(key, Some(image));
        }
        let login = if config.account.is_empty() {
            Some(Login::new(&config, None))
        } else {
            backend.restore(config.clone());
            None
        };
        let menu = menu::install(&backend).map_err(|e| eprintln!("Menü: {e}")).ok();
        Ok(Self {
            autostart: None,
            store: Store::new(backend.clone()),
            screen: None,
            windows: Vec::new(),
            window_count: 0,
            account: account::Account::default(),
            activity: social::Activity::default(),
            comments_open: false,
            page: Page::Photos,
            shell,
            data: Data::default(),
            people_view: PeopleView::default(),
            places: Places::default(),
            pin: Pin::default(),
            settings: pages::Settings::default(),
            album_search: String::new(),
            detailed: None,
            views: 0,
            dialog: None,
            popup: None,
            notice: None,
            trashing: Vec::new(),
            uploads: Uploads::new(backend.clone()),
            admin_loaded: Instant::now(),
            info: Info::new(backend.clone()),
            backend,
            inbox,
            config,
            images,
            timeline,
            viewer: None,
            login,
            _menu: menu,
            #[cfg(feature = "devtools")]
            dev: dev::Script::from_env(),
        })
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.inbox.try_recv() {
            match msg {
                Msg::Run(f) => f(self),
                Msg::Ready(client, config) => {
                    if (&config.server, &config.account) != (&self.config.server, &self.config.account) {
                        self.reset_views();
                    }
                    self.config = Config {
                        server: config.server,
                        account: config.account,
                        api_key_login: config.api_key_login,
                        ..self.config.clone()
                    };
                    self.config.save();
                    self.login = None;
                    // Bis zur ersten Prüfung nicht „offline“ zeigen.
                    self.data.live.online = true;
                    self.backend.activate(client);
                    self.uploads.watch(self.config.watched());
                    self.store.clear();
                    self.backend.load_people();
                    self.backend.load_albums();
                    self.backend.load_notifications();
                    self.load_page();
                    self.timeline.retry();
                    self.images.retry_failed();
                }
                Msg::LoginFailed(text) => {
                    if let Some(login) = &mut self.login {
                        login.busy = false;
                        login.message = Some(text);
                    }
                }
                Msg::LoggedOut(text) => {
                    self.backend.forget_client();
                    self.close_detailed();
                    self.viewer = None;
                    self.close_windows();
                    self.dialog = None;
                    self.popup = None;
                    self.login = Some(Login::new(&self.config, text));
                }
                Msg::Months(view, months) => {
                    if let Some(timeline) = self.timeline_for(view) {
                        timeline.set_months(months);
                    }
                }
                Msg::Month { view, key, photos, fetched, still_stale } => {
                    if let Some(timeline) = self.timeline_for(view) {
                        timeline.month_loaded(&key, photos, fetched, still_stale);
                    }
                }
                Msg::People(people) => {
                    if let Some(d) = &mut self.detailed
                        && let Some(person) = people.iter().find(|p| Some(p.id) == d.person)
                    {
                        d.title = people::name_of(person).unwrap_or("Unbenannte Person").to_owned();
                    }
                    self.data.people = Some(people);
                }
                Msg::Markers(markers) => self.places.set_markers(markers),
                Msg::Edited(edit) => self.edited(&edit),
                Msg::Notice(text) => self.say(text),
                Msg::Live(live) => {
                    if live.online && !self.data.live.online {
                        self.timeline.retry();
                        self.images.retry_failed();
                    }
                    self.data.live = live;
                }
                Msg::Me(me, prefs) => {
                    self.data.me = Some(me);
                    self.data.prefs = prefs;
                }
                Msg::Albums(albums) => {
                    if let Some(d) = &mut self.detailed
                        && let Scope::Album(id) = d.timeline.scope
                        && let Some(album) = albums.iter().find(|a| a.id == id)
                    {
                        d.title.clone_from(&album.album_name);
                    }
                    self.data.albums = Some(albums);
                }
                Msg::Partners(partners) => self.data.partners = partners,
                Msg::Explore(fields) => self.data.explore = Some(fields),
                Msg::Notifications(list) => self.data.notifications = list,
                Msg::Account(counts, sessions) => self.data.account = Some((counts, sessions)),
                Msg::Admin(stats, queues) => self.data.admin = Some((stats, queues)),
                Msg::Found { view, page, photos, more } => {
                    if let Some(d) = self.detailed.as_mut().filter(|d| d.timeline.view == view)
                        && let Some(search) = &mut d.search
                    {
                        search.busy = false;
                        search.next = more.then_some(page + 1);
                        d.timeline.append(photos);
                    }
                }
                Msg::Lock(status) => {
                    if self.page == Page::Locked {
                        if status.is_elevated && self.detailed.is_none() {
                            self.open_root(Scope::Locked);
                        }
                        self.data.lock = Some(status);
                    } else if status.is_elevated {
                        // Seite inzwischen verlassen: gleich wieder sperren.
                        self.backend.lock();
                    }
                }
                Msg::AssetsEdited(edit, ids) => self.assets_edited(&edit, &ids),
                Msg::AlbumCreated(album) => {
                    self.backend.load_albums();
                    let id = album.id;
                    self.say(format!("Album „{}“ erstellt.", album.album_name));
                    self.data.albums.get_or_insert_default().push(album);
                    if self.page == Page::Albums && self.detailed.is_none() {
                        self.open_album(id);
                    }
                }
                Msg::AlbumDeleted(id) => {
                    if self.detailed.as_ref().is_some_and(|d| d.timeline.scope == Scope::Album(id)) {
                        self.viewer = None;
                        self.close_detailed();
                    }
                    self.backend.load_albums();
                }
                Msg::TrashChanged => {
                    self.notice = None;
                    self.reload();
                }
                Msg::Uploaded => {
                    self.backend.load_albums();
                    self.refresh_detailed();
                }
                Msg::Picked(files, album) => self.uploads.add(files, album),
                Msg::Saved(path) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    self.notice = Some(Notice {
                        text: format!("„{name}“ ist in deinen Downloads."),
                        since: Instant::now(),
                        action: Some(("Im Finder zeigen", NoticeAction::Reveal(path))),
                    });
                }
                Msg::Image(key, image) => self.images.finished(key, image),
                Msg::Detail(id, asset) => self.info.loaded(id, asset),
                Msg::Menu(command) => self.command(ctx, command),
            }
        }
    }

    fn open_window(&mut self, view: Box<dyn View>) {
        self.window_count += 1;
        self.windows.push(Window { id: self.window_count, view, busy: false });
    }

    /// Schließt Fenster und Seite samt allem, was darin getippt wurde.
    fn close_windows(&mut self) {
        self.windows.clear();
        self.screen = None;
        self.account = account::Account::default();
    }

    /// Ändert die offene Seite, falls sie noch die erwartete ist.
    fn with_screen<T: View>(&mut self, f: impl FnOnce(&mut T)) {
        if let Some(screen) = &mut self.screen
            && let Some(screen) = (&mut **screen as &mut dyn std::any::Any).downcast_mut::<T>()
        {
            f(screen);
        }
    }

    /// Zeichnet mit Zugriff auf die gemeinsamen Daten und erledigt danach, was angeklickt wurde.
    fn with_cx<R>(&mut self, f: impl FnOnce(&mut Self, &mut Cx) -> R) -> R {
        // Die Teile kurz herausnehmen, damit `f` den Rest der App frei benutzen kann.
        let mut store = std::mem::replace(&mut self.store, Store::new(self.backend.clone()));
        let mut images = std::mem::replace(&mut self.images, Images::new(self.backend.clone()));
        let data = std::mem::take(&mut self.data);
        let server = self.config.server.clone();
        let mut cx = Cx {
            store: &mut store,
            images: &mut images,
            data: &data,
            server: &server,
            later: Vec::new(),
            window: None,
        };
        let result = f(self, &mut cx);
        let later = cx.later;
        (self.store, self.images, self.data) = (store, images, data);
        for f in later {
            f(self);
        }
        result
    }

    /// Fotos haben sich auf dem Server geändert: überall frisch holen.
    fn photos_changed(&mut self) {
        if let Err(e) = self.backend.cache.mark_all_stale() {
            eprintln!("{e}");
        }
        self.timeline.clear_selection();
        if let Some(d) = &mut self.detailed {
            d.timeline.clear_selection();
        }
        if let Some(viewer) = &mut self.viewer {
            viewer.variant = None;
        }
        self.info.refresh();
        self.store.refresh("");
        self.backend.sync_soon();
        self.refresh_detailed();
    }

    fn await_edit(&mut self, photo: &Photo) {
        self.say("Wird auf dem Server berechnet …");
        self.backend.await_edit(photo.id, photo.thumbhash.clone());
    }

    fn open_tag(&mut self, id: Uuid, name: String) {
        self.open(name, None, Scope::Tag(id));
    }

    /// Feste Auswahl von Fotos; `start` öffnet gleich eines davon groß.
    fn open_photos(&mut self, title: String, photos: Vec<Photo>, start: Option<usize>) {
        self.open(title, None, Scope::List);
        if let Some(d) = &mut self.detailed {
            d.timeline.append(photos);
            if let Some(photo) = start {
                self.viewer = Viewer::new(&d.timeline, timeline::At { month: 0, photo });
            }
        }
    }

    /// Zeigt eine Erinnerung gleich als Diashow.
    fn open_memory(&mut self, memory: &Value) {
        self.open_photos(library::memory_title(memory), store::photos(memory.list("assets")), Some(0));
        if let Some(d) = &mut self.detailed {
            d.memory = Some(memory.clone());
        }
        if let Some(viewer) = &mut self.viewer {
            viewer.start_slideshow();
        }
        if memory["seenAt"].is_null() {
            let body = json!({ "seenAt": dates::iso_utc(dates::now()) });
            self.store.call(Call::patch(format!("memories/{}", memory.text("id")), body));
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), since: Instant::now(), action: None });
    }

    /// Zeitleiste, zu der eine Antwort gehört; `None`, wenn die Ansicht schon zu ist.
    fn timeline_for(&mut self, view: u64) -> Option<&mut Timeline> {
        match &mut self.detailed {
            _ if view == 0 => Some(&mut self.timeline),
            Some(d) if d.timeline.view == view => Some(&mut d.timeline),
            _ => None,
        }
    }

    /// Die Zeitleiste, die gerade zu sehen ist.
    fn shown(&mut self) -> &mut Timeline {
        match &mut self.detailed {
            Some(d) => &mut d.timeline,
            None => &mut self.timeline,
        }
    }

    fn open(&mut self, title: String, person: Option<Uuid>, scope: Scope) {
        self.close_detailed();
        self.viewer = None;
        self.timeline.clear_selection();
        self.views += 1;
        if scope != Scope::List {
            self.backend.load_scope(self.views, scope);
        }
        let timeline = Timeline::new(self.backend.clone(), self.config.row_height, scope, self.views);
        self.detailed = Some(Detailed { title, person, timeline, root: false, search: None, memory: None });
    }

    fn open_root(&mut self, scope: Scope) {
        self.open(self.page.title().to_owned(), None, scope);
        if let Some(d) = &mut self.detailed {
            d.root = true;
        }
    }

    fn open_person(&mut self, id: Uuid) {
        let person = self.data.people.iter().flatten().find(|p| p.id == id);
        let title = person.and_then(people::name_of).unwrap_or("Unbenannte Person").to_owned();
        self.open(title, Some(id), Scope::Person(id));
    }

    fn open_album(&mut self, id: Uuid) {
        let album = self.data.albums.iter().flatten().find(|a| a.id == id);
        let title = album.map_or_else(|| "Album".to_owned(), |a| a.album_name.clone());
        self.open(title, None, Scope::Album(id));
    }

    fn start_search(&mut self, search: Search) {
        let title = match &search {
            Search::Smart(t) | Search::FileName(t) | Search::Description(t) => format!("Suche: {t}"),
            Search::City(t) => t.clone(),
            Search::Large => "Große Dateien".to_owned(),
        };
        // Orte und große Dateien gehören zu ihrer Seite, von dort geht es zurück.
        let root = !matches!(search, Search::City(_) | Search::Large);
        if root && self.page == Page::Locked {
            self.close_detailed();
        }
        if root {
            self.page = Page::Search;
        }
        self.open(title, None, Scope::List);
        self.backend.search(self.views, search.clone(), 1);
        if let Some(d) = &mut self.detailed {
            d.root = root;
            d.search = Some(Searching { search, next: None, busy: true });
        }
    }

    fn close_detailed(&mut self) {
        if let Some(mut d) = self.detailed.take() {
            d.timeline.clear();
            if d.timeline.scope == Scope::Locked {
                self.backend.lock();
                self.images.forget_private();
                self.info.clear();
                self.data.lock = None;
            }
        }
    }

    fn go_to(&mut self, page: Page) {
        self.close_detailed();
        self.viewer = None;
        self.shell.close_panels();
        self.timeline.clear_selection();
        if page == self.page && page == Page::Photos {
            self.timeline.scroll_to_start();
        }
        self.page = page;
        self.close_windows();
        self.store.expire();
        self.screen = match page {
            Page::Duplicates => Some(Box::new(tools::Duplicates::default())),
            Page::Geo => Some(Box::new(tools::Geo::default())),
            Page::Workflows => Some(Box::new(workflows::Workflows::default())),
            Page::Links => Some(Box::new(social::Links)),
            Page::Tags => Some(Box::new(library::Tags::default())),
            Page::Folders => Some(Box::new(library::Folders::default())),
            Page::Memories => Some(Box::new(library::Memories::default())),
            Page::Users => Some(Box::new(admin::Users)),
            Page::Libraries => Some(Box::new(admin::Libraries)),
            Page::ServerSettings => Some(Box::new(admin::ServerSettings::default())),
            Page::Maintenance => Some(Box::new(admin::Maintenance::default())),
            Page::Backups => Some(Box::new(backups::Backups::default())),
            _ => None,
        };
        self.pin = Pin::default();
        self.settings.reset();
        self.load_page();
    }

    /// Lädt, was die aktuelle Seite braucht.
    fn load_page(&mut self) {
        match self.page {
            Page::Workflows => {
                self.backend.load_albums();
                self.backend.load_people();
            }
            Page::Explore => {
                self.backend.load_explore();
                self.backend.load_people();
            }
            Page::Map => self.backend.load_markers(),
            Page::People => self.backend.load_people(),
            Page::Sharing => {
                self.backend.load_partners();
                self.backend.load_albums();
            }
            Page::Albums => self.backend.load_albums(),
            Page::Favorites => self.open_root(Scope::Favorites),
            Page::Archive => self.open_root(Scope::Archive),
            Page::Trash => self.open_root(Scope::Trash),
            Page::Recent => self.open_root(Scope::Recent),
            Page::Locked => self.backend.load_lock(),
            Page::Settings => {
                self.backend.load_account();
                self.autostart = autostart::available().then(autostart::is_on);
            }
            Page::Admin => self.backend.load_admin(),
            _ => {}
        }
    }

    fn refresh_detailed(&mut self) {
        if let Some(d) = self.detailed.as_ref().filter(|d| d.timeline.scope != Scope::List) {
            self.backend.load_scope(d.timeline.view, d.timeline.scope);
        }
    }

    fn reload(&mut self) {
        self.backend.sync_soon();
        self.info.refresh();
        self.store.refresh("");
        self.backend.load_notifications();
        if self.detailed.is_some() {
            self.refresh_detailed();
            self.backend.load_people();
            self.backend.load_albums();
        } else {
            self.load_page();
        }
    }

    fn edited(&mut self, edit: &Edit) {
        self.info.refresh();
        self.backend.load_people();
        let shown = self.detailed.as_ref().and_then(|d| d.person);
        match edit {
            // Die angezeigte Person ist in einer anderen aufgegangen.
            Edit::Merge { keep, others } if shown.is_some_and(|id| others.contains(&id)) => {
                let in_viewer = self.viewer.is_some();
                if !in_viewer {
                    self.open_person(*keep);
                } else if let Some(d) = &mut self.detailed {
                    d.person = Some(*keep);
                    d.timeline.scope = Scope::Person(*keep);
                    self.backend.load_scope(d.timeline.view, d.timeline.scope);
                }
            }
            Edit::Merge { .. } | Edit::Assign { .. } => {
                if shown.is_some() {
                    self.refresh_detailed();
                }
            }
            Edit::Change { .. } => {}
        }
    }

    fn edit_assets(&mut self, photos: &[Photo], edit: AssetEdit) {
        if photos.is_empty() {
            return;
        }
        if edit == AssetEdit::Trash {
            self.trashing.extend_from_slice(photos);
        }
        self.backend.edit_assets(photos, edit);
    }

    /// Der Server hat die Änderung übernommen: Ansichten sofort anpassen.
    fn assets_edited(&mut self, edit: &AssetEdit, ids: &HashSet<Uuid>) {
        let n = count(ids.len());
        let detailed = self.detailed.as_mut().map(|d| &mut d.timeline);
        for timeline in detailed.into_iter().chain([&mut self.timeline]) {
            let scope = timeline.scope;
            let gone = match edit {
                AssetEdit::Favorite(on) => {
                    timeline.set_favorite(ids, *on);
                    scope == Scope::Favorites && !on
                }
                AssetEdit::Archive(true) => !matches!(
                    scope,
                    Scope::Archive | Scope::Favorites | Scope::Album(_) | Scope::Trash | Scope::List
                ),
                AssetEdit::Archive(false) => scope == Scope::Archive,
                AssetEdit::Lock(true) => scope != Scope::Locked,
                AssetEdit::Lock(false) => scope == Scope::Locked,
                AssetEdit::Trash | AssetEdit::DeleteForever => true,
                AssetEdit::Restore => scope == Scope::Trash,
                AssetEdit::RemoveFromAlbum(id) => scope == Scope::Album(*id),
                AssetEdit::AddToAlbum(_) => false,
            };
            if gone {
                timeline.remove(ids);
            }
            timeline.clear_selection();
        }
        match edit {
            AssetEdit::Archive(true) => self.say(format!("{n} archiviert.")),
            AssetEdit::Archive(false) => self.say(format!("{n} aus dem Archiv geholt.")),
            AssetEdit::Lock(true) => self.say(format!("{n} in den gesperrten Ordner verschoben.")),
            AssetEdit::Lock(false) => self.say(format!("{n} aus dem gesperrten Ordner geholt.")),
            AssetEdit::DeleteForever => self.say(format!("{n} endgültig gelöscht.")),
            AssetEdit::Restore => self.say(format!("{n} wiederhergestellt.")),
            AssetEdit::AddToAlbum(_) => self.say(format!("{n} zum Album hinzugefügt.")),
            AssetEdit::RemoveFromAlbum(_) => self.say(format!("{n} aus dem Album entfernt.")),
            AssetEdit::Trash => {
                let photos = self.trashing.extract_if(.., |p| ids.contains(&p.id)).collect();
                self.notice = Some(Notice {
                    text: format!("{n} in den Papierkorb gelegt."),
                    since: Instant::now(),
                    action: Some(("Rückgängig", NoticeAction::Restore(photos))),
                });
            }
            AssetEdit::Favorite(_) => {}
        }
        if !matches!(edit, AssetEdit::Favorite(_)) {
            self.backend.load_albums();
        }
        self.refresh_detailed();
    }

    fn reset_views(&mut self) {
        self.close_detailed();
        self.page = Page::Photos;
        self.close_windows();
        self.store.clear();
        self.data = Data::default();
        self.people_view = PeopleView::default();
        self.places = Places::default();
        self.dialog = None;
        self.popup = None;
        self.notice = None;
        self.trashing.clear();
        self.viewer = None;
        self.shell.close_panels();
        self.shell.search.clear();
        self.uploads.clear();
        self.timeline.clear();
        self.images.clear();
        self.info.clear();
    }

    fn command(&mut self, ctx: &egui::Context, command: Command) {
        if self.login.is_some() {
            return;
        }
        match command {
            Command::Reload => self.reload(),
            Command::Licenses => match licenses() {
                Some(file) => open_in_system(file.as_os_str(), false),
                None => self.say("Die Lizenzen liegen nur der fertigen App bei."),
            },
            Command::Logout => self.popup = Some(Popup::Logout),
            Command::Bigger => self.resize_rows(1.2),
            Command::Smaller => self.resize_rows(1.0 / 1.2),
            Command::Info => self.toggle_info(),
            Command::Fullscreen => toggle_fullscreen(ctx),
            Command::Photos => self.go_to(Page::Photos),
            Command::People => self.go_to(Page::People),
            Command::Places => self.go_to(Page::Map),
            Command::Albums => self.go_to(Page::Albums),
            Command::Upload => self.pick_files(),
        }
    }

    fn resize_rows(&mut self, factor: f32) {
        self.config.row_height =
            (self.config.row_height * factor).clamp(*ROW_HEIGHTS.start(), *ROW_HEIGHTS.end());
        self.config.save();
    }

    fn toggle_info(&mut self) {
        self.config.info_open = !self.config.info_open;
        self.config.save();
    }

    fn logout(&mut self) {
        self.backend.logout(self.config.clone());
        self.reset_views();
        self.config.account.clear();
        self.config.save();
        self.login = Some(Login::new(&self.config, None));
    }

    /// Album, in das hochgeladen wird, wenn gerade eines offen ist.
    fn upload_album(&self) -> Option<Uuid> {
        match self.detailed.as_ref()?.timeline.scope {
            Scope::Album(id) => Some(id),
            _ => None,
        }
    }

    fn pick_files(&mut self) {
        if self.page == Page::Locked {
            return self.say("Hochladen geht nicht im gesperrten Ordner.");
        }
        let album = self.upload_album();
        let dialog = rfd::AsyncFileDialog::new().set_title("Fotos und Videos hochladen").pick_files();
        let backend = self.backend.clone();
        self.backend.spawn(async move {
            if let Some(files) = dialog.await {
                let files = files.iter().map(|f| f.path().to_owned()).collect();
                backend.send(Msg::Picked(files, album));
            }
        });
    }

    fn pick_folder(&mut self) {
        let dialog = rfd::AsyncFileDialog::new().set_title("Ordner zum Hochladen auswählen").pick_folder();
        let (backend, owner) = (self.backend.clone(), self.config.owner());
        let epoch = backend.epoch();
        self.backend.spawn(async move {
            if let Some(folder) = dialog.await {
                let watch = config::Watch { folder: folder.path().to_owned(), owner };
                backend.send_for(epoch, Msg::Run(Box::new(move |app| app.set_watch(Some(watch)))));
            }
        });
    }

    fn set_watch(&mut self, watch: Option<config::Watch>) {
        self.config.watch = watch;
        self.config.save();
        self.uploads.watch(self.config.watched());
    }

    fn pick_picture(&mut self) {
        let types = ["jpg", "jpeg", "png", "webp", "heic"];
        let dialog = rfd::AsyncFileDialog::new().add_filter("Bilder", &types).pick_file();
        let backend = self.backend.clone();
        self.backend.spawn(async move {
            let Some(file) = dialog.await else { return };
            let data = file.read().await;
            let call =
                move |c: immich_api::Client| async move { c.set_profile_image(file.file_name(), data).await };
            let after = backend.clone();
            backend.request("Profilbild", call, move |()| {
                after.sync_soon();
                Msg::Notice("Profilbild geändert.".into())
            });
        });
    }

    /// Dateien aus dem Finder.
    fn drop_files(&mut self, ctx: &egui::Context) {
        let (hover, files) = ctx.input(|i| {
            let files: Vec<_> = i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect();
            (!i.raw.hovered_files.is_empty(), files)
        });
        if !files.is_empty() {
            if self.page == Page::Locked {
                return self.say("Hochladen geht nicht im gesperrten Ordner.");
            }
            let album = self.upload_album();
            self.uploads.add(files, album);
        }
        if hover {
            let painter =
                ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("ablegen")));
            let area = ctx.content_rect();
            painter.rect_filled(area, 0.0, egui::Color32::from_black_alpha(190));
            theme::paint_icon(
                &painter,
                area.center() - vec2(0.0, 40.0),
                icon::UPLOAD,
                72.0,
                egui::Color32::WHITE,
            );
            let text = "Loslassen zum Hochladen";
            let at = area.center() + vec2(0.0, 24.0);
            painter.text(at, egui::Align2::CENTER_CENTER, text, theme::medium(20.0), egui::Color32::WHITE);
        }
    }

    fn act(&mut self, ctx: &egui::Context, action: Do) {
        match action {
            Do::Go(page) => self.go_to(page),
            Do::Search(search) => self.start_search(search),
            Do::Upload => self.pick_files(),
            Do::Theme => {
                let dark = ctx.global_style().visuals.dark_mode;
                self.set_dark(ctx, Some(!dark));
            }
            Do::Logout => self.popup = Some(Popup::Logout),
            Do::Picture => self.pick_picture(),
            Do::Notifications => self.backend.load_notifications(),
            Do::ReadNotifications => {
                let ids: Vec<Uuid> = self.data.notifications.iter().map(|n| n.id).collect();
                let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs() as i64);
                let call = move |c: immich_api::Client| async move {
                    c.read_notifications(&ids, &dates::iso_utc(now)).await?;
                    c.notifications().await
                };
                self.backend.request("Benachrichtigungen", call, Msg::Notifications);
            }
        }
    }

    fn set_dark(&mut self, ctx: &egui::Context, dark: Option<bool>) {
        self.config.dark = dark;
        self.config.save();
        set_theme(ctx, dark);
    }

    fn page_action(&mut self, ctx: &egui::Context, action: pages::Action) {
        use pages::Action as A;
        match action {
            A::Go(page) => self.go_to(page),
            A::Search(search) => self.start_search(search),
            A::OpenPerson(id) => self.open_person(id),
            A::OpenAlbum(id) => self.open_album(id),
            A::OpenPartner(user) => self.open(user.label().to_owned(), None, Scope::Partner(user.id)),
            A::NewAlbum => self.popup = Some(Popup::AlbumName(None, String::new())),
            A::Unlock { pin, create } => self.backend.unlock(pin, create),
            A::Rename(name) => {
                let backend = self.backend.clone();
                let call = move |c: immich_api::Client| async move { c.rename_me(&name).await };
                self.backend.request("Name", call, move |_| {
                    backend.sync_soon();
                    Msg::Notice("Name geändert.".into())
                });
            }
            A::Picture => self.pick_picture(),
            A::EndSession(id) => {
                let call = move |c: immich_api::Client| async move {
                    c.end_session(id).await?;
                    Ok((c.my_counts().await?, c.sessions().await?))
                };
                self.backend.request("Gerät abmelden", call, |(n, s)| Msg::Account(n, s));
            }
            A::Dark(dark) => self.set_dark(ctx, dark),
            A::CacheSize(gb) => {
                self.config.cache_gb = gb;
                self.config.save();
                self.backend.cache.set_limit(u64::from(gb) << 30);
            }
            A::Watch(true) => self.pick_folder(),
            A::Watch(false) => self.set_watch(None),
            A::Autostart(on) => {
                if let Err(e) = autostart::set(on) {
                    self.say(format!("Automatischer Start: {e}"));
                }
                self.autostart = Some(autostart::is_on());
                if on && self.autostart == Some(false) {
                    self.say("Bitte in den Systemeinstellungen unter „Anmeldeobjekte“ erlauben.");
                }
            }
            A::PauseQueue(name, paused) => {
                let call = move |c: immich_api::Client| async move {
                    c.pause_queue(&name, paused).await?;
                    Ok((c.server_stats().await?, c.queues().await?))
                };
                self.backend.request("Server-Task", call, |(s, q)| Msg::Admin(s, q));
            }
        }
    }

    /// Ersetzt die Kopfzeile, solange Fotos ausgewählt sind.
    fn selection_bar(&mut self, ui: &mut egui::Ui) {
        let scope = self.shown().scope;
        let photos: Vec<Photo> = self.shown().selected.values().cloned().collect();
        let c = theme::of(ui);
        let (mut clear, mut all, mut edit, mut popup) = (false, false, None, None);
        let (mut download, mut more) = (false, None);
        Panel::top("kopf").frame(Frame::new().fill(c.bg).inner_margin(8)).exact_size(shell::HEADER).show(
            ui,
            |ui| {
                Frame::new().fill(c.field).corner_radius(30).inner_margin(Margin::symmetric(12, 8)).show(
                    ui,
                    |ui| {
                        ui.horizontal_centered(|ui| {
                            clear = theme::icon_button(ui, icon::CLOSE, "Auswahl aufheben").clicked();
                            let text = format!("{} ausgewählt", photos.len());
                            ui.label(RichText::new(text).font(theme::medium(16.0)).color(c.primary));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let mut add = |ui: &mut egui::Ui, sign, text, what| {
                                    if theme::icon_button(ui, sign, text).clicked() {
                                        edit = Some(what);
                                    }
                                };
                                let own = !matches!(scope, Scope::Partner(_));
                                if scope == Scope::Trash {
                                    add(ui, icon::RESTORE, "Wiederherstellen", AssetEdit::Restore);
                                    if theme::icon_button(ui, icon::DELETE_FOREVER, "Endgültig löschen")
                                        .clicked()
                                    {
                                        popup = Some(Popup::DeleteForever(photos.clone()));
                                    }
                                } else if scope == Scope::Locked {
                                    if theme::icon_button(ui, icon::DELETE_FOREVER, "Endgültig löschen")
                                        .clicked()
                                    {
                                        popup = Some(Popup::DeleteForever(photos.clone()));
                                    }
                                    let text = "Aus gesperrtem Ordner entfernen";
                                    add(ui, icon::UNLOCK, text, AssetEdit::Lock(false));
                                    download =
                                        theme::icon_button(ui, icon::DOWNLOAD, "Herunterladen").clicked();
                                } else {
                                    if own {
                                        add(ui, icon::DELETE, "In den Papierkorb", AssetEdit::Trash);
                                        let text = "In den gesperrten Ordner verschieben";
                                        add(ui, icon::LOCK, text, AssetEdit::Lock(true));
                                        if scope == Scope::Archive {
                                            add(
                                                ui,
                                                icon::UNARCHIVE,
                                                "Dearchivieren",
                                                AssetEdit::Archive(false),
                                            );
                                        } else {
                                            add(ui, icon::ARCHIVE, "Archivieren", AssetEdit::Archive(true));
                                        }
                                        if photos.iter().all(|p| p.is_favorite) {
                                            add(
                                                ui,
                                                icon::HEART_ON,
                                                "Favorit entfernen",
                                                AssetEdit::Favorite(false),
                                            );
                                        } else {
                                            add(ui, icon::HEART, "Favorit", AssetEdit::Favorite(true));
                                        }
                                    }
                                    if let Scope::Album(id) = scope {
                                        let text = "Aus Album entfernen (Foto bleibt erhalten)";
                                        add(ui, icon::CLOSE, text, AssetEdit::RemoveFromAlbum(id));
                                        if let [photo] = &photos[..]
                                            && theme::icon_button(ui, icon::COVER, "Als Titelbild").clicked()
                                        {
                                            self.set_cover(id, photo.id);
                                        }
                                    }
                                    download =
                                        theme::icon_button(ui, icon::DOWNLOAD, "Herunterladen").clicked();
                                    if theme::icon_button(ui, icon::PLUS, "Zu Album hinzufügen").clicked() {
                                        popup =
                                            Some(Popup::PickAlbum(photos.clone(), AlbumPicker::default()));
                                    }
                                }
                                if scope != Scope::Trash && !matches!(scope, Scope::Partner(_)) {
                                    theme::more_menu(ui, |ui| {
                                        for (what, text) in Bulk::ALL {
                                            let fits = match what {
                                                Bulk::Stack => photos.len() > 1 && scope != Scope::Locked,
                                                Bulk::Link => scope != Scope::Locked,
                                                _ => true,
                                            };
                                            if fits && ui.button(text).clicked() {
                                                more = Some(what);
                                                ui.close();
                                            }
                                        }
                                    });
                                }
                                all = theme::icon_button(ui, icon::SELECT_ALL, "Alle geladenen auswählen")
                                    .clicked();
                            });
                        });
                    },
                );
            },
        );
        if all {
            self.shown().select_all();
        }
        if download {
            self.say("Wird heruntergeladen …");
            self.backend.download(photos.iter().map(|p| p.id).collect());
            clear = true;
        }
        if let Some(edit) = edit {
            self.edit_assets(&photos, edit);
        }
        if let Some(more) = more {
            self.bulk(more, photos);
        }
        if popup.is_some() {
            self.popup = popup;
        }
        if clear {
            self.shown().clear_selection();
        }
    }

    fn bulk(&mut self, what: Bulk, mut photos: Vec<Photo>) {
        // Neueste zuerst, damit beim Stapeln das neueste Foto oben liegt.
        photos.sort_by_key(|p| std::cmp::Reverse(p.local_time));
        let view: Box<dyn View> = match what {
            Bulk::Stack => return self.store.call(edit::stack(&photos)),
            Bulk::Link => Box::new(social::LinkWindow::photos(photos.iter().map(|p| p.id).collect())),
            Bulk::Tags => Box::new(edit::TagWindow::new(photos)),
            Bulk::Date => Box::new(edit::DateWindow::new(photos, None)),
            Bulk::Place => Box::new(edit::PlaceWindow::new(photos, None)),
            Bulk::Text => Box::new(edit::TextWindow::new(photos)),
        };
        self.open_window(view);
    }

    fn set_cover(&self, album: Uuid, photo: Uuid) {
        let backend = self.backend.clone();
        let call = move |c: immich_api::Client| async move { c.set_album_cover(album, photo).await };
        self.backend.request("Titelbild", call, move |()| {
            backend.load_albums();
            Msg::Notice("Titelbild geändert.".into())
        });
    }

    /// Zeile mit dem Namen der Seite und ihren Aktionen.
    fn title_bar(&mut self, ui: &mut egui::Ui) {
        if self.page == Page::Photos && self.detailed.is_none() {
            return;
        }
        let c = theme::of(ui);
        let frame = Frame::new().fill(c.bg).inner_margin(Margin::symmetric(16, 0));
        Panel::top("titel").frame(frame).exact_size(64.0).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let title = match &self.detailed {
                    Some(d) => d.title.clone(),
                    None => self.page.title().to_owned(),
                };
                let back = self.detailed.as_ref().is_some_and(|d| !d.root);
                let up = self.page.parent().filter(|_| self.detailed.is_none());
                if (back || up.is_some()) && theme::icon_button(ui, icon::BACK, "Zurück (Esc)").clicked() {
                    match up {
                        Some(page) => return self.go_to(page),
                        None => self.close_detailed(),
                    }
                }
                ui.label(RichText::new(title).font(theme::medium(16.0)));
                let total = self.detailed.as_ref().map_or(0, |d| d.timeline.total());
                let more =
                    self.detailed.as_ref().and_then(|d| d.search.as_ref()).is_some_and(|s| s.next.is_some());
                if total > 0 && !more {
                    ui.label(RichText::new(thousands(total)).color(c.muted));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.title_actions(ui, total));
            });
        });
    }

    fn title_actions(&mut self, ui: &mut egui::Ui, total: u32) {
        if self.detailed.is_none()
            && let Some(mut screen) = self.screen.take()
        {
            self.with_cx(|_, cx| screen.actions(ui, cx));
            // Ein Klick kann zu einer anderen Seite geführt haben.
            self.screen.get_or_insert(screen);
            return;
        }
        self.memory_actions(ui);
        let shows = self.detailed.as_ref().is_some_and(|d| d.timeline.scope != Scope::Trash);
        if shows && total > 0 && theme::icon_button(ui, icon::SLIDESHOW, "Diashow").clicked() {
            self.start_slideshow();
        }
        match self.detailed.as_ref().map(|d| (d.timeline.scope, d.person)) {
            Some((Scope::Trash, _)) if total > 0 => {
                if theme::text_button(ui, icon::DELETE_FOREVER, "Papierkorb leeren").clicked() {
                    self.popup = Some(Popup::EmptyTrash);
                }
                if theme::text_button(ui, icon::RESTORE, "Alle wiederherstellen").clicked() {
                    let call = |c: immich_api::Client| async move { c.restore_trash().await };
                    self.backend.request("Papierkorb", call, |()| Msg::TrashChanged);
                }
            }
            Some((Scope::Locked, _)) if theme::text_button(ui, icon::LOCK, "Sperren").clicked() => {
                self.go_to(Page::Photos);
            }
            Some((Scope::Album(id), _)) => {
                let me = self.data.me.as_ref().map(|m| m.id);
                let album = self.data.albums.iter().flatten().find(|a| a.id == id);
                let Some((album, me)) = album.zip(me) else { return };
                let (name, comments) = (album.album_name.clone(), album.shared && album.is_activity_enabled);
                let mine = album.owner().is_some_and(|o| o.id == me);
                if comments && theme::icon_button(ui, icon::COMMENT, "Kommentare").clicked() {
                    self.comments_open = !self.comments_open;
                }
                if !mine {
                    if theme::text_button(ui, icon::LOGOUT, "Album verlassen").clicked() {
                        let call = Call::delete(format!("albums/{id}/user/{me}")).what("Album");
                        let call = call.then(move |app, _| app.backend.send(Msg::AlbumDeleted(id)));
                        let text = format!("Du siehst „{name}“ dann nicht mehr.");
                        self.with_cx(|_, cx| cx.confirm("Album verlassen?", text, "Verlassen", call));
                    }
                    return;
                }
                if theme::icon_button(ui, icon::DELETE, "Album löschen").clicked() {
                    self.popup = Some(Popup::DeleteAlbum(id, name));
                } else if theme::text_button(ui, icon::SHARE, "Teilen und Optionen").clicked() {
                    self.open_window(Box::new(social::AlbumOptions::new(id)));
                }
            }
            Some((_, Some(person))) => {
                let person = self.data.people.iter().flatten().find(|p| p.id == person);
                if let Some(person) = person
                    && theme::text_button(ui, icon::PENCIL, "Bearbeiten").clicked()
                {
                    self.dialog = Some(Dialog::person(person));
                }
            }
            None if matches!(self.page, Page::Albums | Page::Sharing) => {
                if theme::text_button(ui, icon::PLUS, "Album erstellen").clicked() {
                    self.page_action(&ui.ctx().clone(), pages::Action::NewAlbum);
                }
            }
            _ => {}
        }
    }

    fn memory_actions(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &mut self.detailed else { return };
        let Some(memory) = &mut d.memory else { return };
        let path = format!("memories/{}", memory.text("id"));
        let saved = memory.flag("isSaved");
        let (sign, text) =
            if saved { (icon::BOOKMARK_ON, "Nicht mehr merken") } else { (icon::BOOKMARK, "Merken") };
        let mut call = None;
        if theme::icon_button(ui, sign, text).clicked() {
            memory["isSaved"] = json!(!saved);
            call = Some(Call::patch(path, json!({ "isSaved": !saved })).refresh("memories"));
        } else if theme::icon_button(ui, icon::DELETE, "Erinnerung entfernen (Fotos bleiben)").clicked() {
            let gone = Call::delete(path).refresh("memories").say("Erinnerung entfernt. Die Fotos bleiben.");
            call = Some(gone.then(|app, _| app.close_detailed()));
        }
        if let Some(call) = call {
            self.store.call(call.what("Erinnerung"));
        }
    }

    /// Ab dem ersten sichtbaren Foto der offenen Ansicht.
    fn start_slideshow(&mut self) {
        let timeline = self.shown();
        if let Some(at) = timeline.nth(0) {
            self.viewer = Viewer::new(self.shown(), at);
            self.viewer.iter_mut().for_each(Viewer::start_slideshow);
        }
    }

    fn browse_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut action = None;
        if self.shown().selected.is_empty() {
            action = self.shell.header(ui, &mut self.images, &info(&self.data, self.page));
        } else {
            self.selection_bar(ui);
        }
        action = self.shell.sidebar(ui, &info(&self.data, self.page)).or(action);
        self.title_bar(ui);
        let c = theme::of(ui);
        let margin =
            if self.detailed.is_some() || matches!(self.page, Page::Photos | Page::Map) { 0 } else { 16 };
        let frame = Frame::new().fill(c.bg).inner_margin(margin);
        CentralPanel::default().frame(frame).show(ui, |ui| {
            if self.detailed.is_some() || self.page == Page::Photos {
                self.photos_ui(ui);
            } else {
                self.page_ui(ui, &ctx);
            }
        });
        if let Some(action) = action {
            self.act(&ctx, action);
        }
    }

    fn page_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some(mut screen) = self.screen.take() {
            if self.page.parent().is_some()
                && !self.blocked()
                && ui.memory(|m| m.focused().is_none())
                && ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                return self.page.parent().into_iter().for_each(|p| self.go_to(p));
            }
            let page = self.page;
            self.with_cx(|_, cx| screen.show(ui, cx));
            // Nur zurücklegen, wenn die Seite nicht inzwischen gewechselt hat.
            if self.page == page {
                self.screen.get_or_insert(screen);
            }
            return;
        }
        if matches!(self.page, Page::Settings | Page::Admin) {
            let action = self.with_cx(|app, cx| {
                if app.page == Page::Admin {
                    return pages::admin(ui, cx);
                }
                app.settings.show(ui, cx, &mut app.account, &app.config, app.autostart)
            });
            if self.page == Page::Admin {
                // Zahlen laufend erneuern, solange die Seite offen ist.
                const EVERY: Duration = Duration::from_secs(3);
                if self.admin_loaded.elapsed() > EVERY {
                    self.admin_loaded = Instant::now();
                    self.backend.load_admin();
                }
                ctx.request_repaint_after(EVERY);
            }
            if let Some(action) = action {
                self.page_action(ctx, action);
            }
            return;
        }
        let (data, images) = (&self.data, &mut self.images);
        let action = match self.page {
            Page::Explore => pages::explore(ui, images, data),
            Page::Albums => pages::albums(ui, images, data, &mut self.album_search),
            Page::Sharing => pages::sharing(ui, images, data),
            Page::Utilities => pages::utilities(ui),
            Page::Locked => self.pin.show(ui, data.lock.as_ref()),
            Page::People => match self.people_view.show(ui, images, data.people.as_deref()) {
                Some(people::Action::Open(id)) => Some(pages::Action::OpenPerson(id)),
                Some(people::Action::Dialog(dialog)) => {
                    self.dialog = Some(*dialog);
                    None
                }
                None => None,
            },
            Page::Map => {
                if let Some((title, area)) = self.places.show(ui, images) {
                    self.open(title, None, Scope::Area(area));
                }
                None
            }
            _ => None,
        };
        if let Some(action) = action {
            self.page_action(ctx, action);
        }
    }

    fn photos_ui(&mut self, ui: &mut egui::Ui) {
        // Kommentare neben einem geteilten Album.
        if let Some(Scope::Album(id)) = self.detailed.as_ref().map(|d| d.timeline.scope)
            && self.comments_open
            && self.has_comments()
        {
            Panel::right("kommentare").resizable(false).exact_size(social::PANEL).show(ui, |ui| {
                self.with_cx(|app, cx| app.activity.show(ui, cx, id, None));
            });
        }
        let on = self.detailed.is_none() && self.data.prefs.memories.enabled;
        let found = on.then(|| self.store.get(&library::today())).flatten();
        let some = found
            .is_some_and(|l| l.as_array().is_some_and(|l| l.iter().any(|m| !m.list("assets").is_empty())));
        self.timeline.set_header(if some { library::STRIP } else { 0.0 });
        let blocked = self.blocked() || ui.memory(|m| m.focused().is_some());
        let pinch = ui.input(|i| i.zoom_delta());
        if pinch != 1.0 && !blocked {
            self.config.row_height =
                (self.config.row_height * pinch).clamp(*ROW_HEIGHTS.start(), *ROW_HEIGHTS.end());
        }
        let trash_days = self.data.live.trash_days;
        let timeline = match &mut self.detailed {
            Some(d) => &mut d.timeline,
            None => &mut self.timeline,
        };
        if timeline.scope == Scope::Trash
            && let Some(days) = trash_days
        {
            let frame = Frame::new().inner_margin(Margin::symmetric(16, 10));
            Panel::top("papierkorb").frame(frame).show_separator_line(false).show(ui, |ui| {
                let text = format!("Objekte im Papierkorb werden nach {days} Tagen endgültig gelöscht.");
                ui.label(RichText::new(text).color(theme::of(ui).muted));
            });
        }
        timeline.keys_blocked = blocked;
        if let Some(at) = timeline.show(ui, &mut self.images, self.config.row_height) {
            self.viewer = Viewer::new(timeline, at);
            ui.ctx().request_repaint();
        }
        if let Some(area) = timeline.header_rect.filter(|_| self.detailed.is_none())
            && let Some(memory) = library::strip(ui, &mut self.images, &mut self.store, area)
        {
            return self.open_memory(&memory);
        }
        let timeline = match &mut self.detailed {
            Some(d) => &mut d.timeline,
            None => &mut self.timeline,
        };
        if timeline.total() == 0 {
            let text = match timeline.scope {
                _ if !timeline.known => "Lädt …",
                Scope::Favorites => {
                    "Füge Favoriten hinzu, um deine besten Bilder und Videos schnell zu finden"
                }
                Scope::Archive => "Archiviere Fotos und Videos, um sie aus deiner Fotoansicht zu entfernen",
                Scope::Trash => "Gelöschte Fotos und Videos werden hier angezeigt.",
                Scope::Album(_) => "Dieses Album ist leer. Wähle unter „Fotos“ Bilder aus und drücke +.",
                Scope::List => "Nichts gefunden.",
                _ => "Keine Fotos.",
            };
            let text = RichText::new(text).size(15.0).color(theme::of(ui).muted);
            ui.centered_and_justified(|ui| ui.label(text));
        }
        let (near_end, selecting) = (timeline.near_end(), !timeline.selected.is_empty());
        if let Some(d) = &mut self.detailed
            && let Some(search) = &mut d.search
            && let Some(page) = search.next.filter(|_| near_end && !search.busy)
        {
            search.busy = true;
            self.backend.search(d.timeline.view, search.search.clone(), page);
        }
        if !blocked && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if selecting {
                self.shown().clear_selection();
            } else if self.detailed.as_ref().is_some_and(|d| !d.root) {
                self.close_detailed();
            }
        }
        if !blocked && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
            self.shown().select_all();
        }
    }

    fn blocked(&self) -> bool {
        self.dialog.is_some() || self.popup.is_some() || !self.windows.is_empty()
    }

    /// Ist ein geteiltes Album mit Kommentaren offen?
    fn has_comments(&self) -> bool {
        let Some(Scope::Album(id)) = self.detailed.as_ref().map(|d| d.timeline.scope) else { return false };
        let album = self.data.albums.iter().flatten().find(|a| a.id == id);
        album.is_some_and(|a| a.shared && a.is_activity_enabled)
    }

    fn viewer_ui(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let blocked = self.blocked();
        let comments = self.has_comments();
        let typing = ui.ctx().text_edit_focused();
        let Some(mut viewer) = self.viewer.take() else { return };
        let timeline = match &mut self.detailed {
            Some(d) => &mut d.timeline,
            None => &mut self.timeline,
        };
        viewer.blocked = blocked;
        viewer.typing = typing;
        viewer.comments = comments;
        viewer.highlight = None;
        let top = viewer.at(timeline).and_then(|at| timeline.photo(at)).cloned();
        let scope = timeline.scope;
        let current = viewer.variant.clone().or_else(|| top.clone());
        let mut request = None;
        if !viewer.in_slideshow()
            && let Some(photo) = &current
        {
            if comments
                && self.comments_open
                && let Scope::Album(album) = scope
            {
                Panel::right("kommentare").resizable(false).exact_size(social::PANEL).show(ui, |ui| {
                    self.with_cx(|app, cx| app.activity.show(ui, cx, album, Some(photo.id)));
                });
            }
            if self.config.info_open {
                let panel = Panel::right("info").resizable(false).exact_size(340.0);
                let fixed = scope == Scope::Trash;
                request =
                    panel.show(ui, |ui| self.with_cx(|app, cx| app.info.show(ui, cx, photo, fixed))).inner;
                viewer.highlight = self.info.highlight;
            }
        }
        // Ein Klick in der Leiste hat zu einer anderen Ansicht geführt.
        if self.viewer.is_some() || self.shown().scope != scope {
            return;
        }
        // Die Fotos eines Stapels nennt der Server erst beim Foto selbst.
        let stacked = top.filter(|p| p.stack_count > 0 && scope != Scope::Trash && !viewer.in_slideshow());
        let stack = stacked.and_then(|p| {
            let asset = self.store.get(&format!("assets/{}", p.id))?;
            self.store.get(&format!("stacks/{}", asset["stack"]["id"].as_str()?))
        });
        let mut options = self.config.slideshow.clone();
        if self.detailed.as_ref().is_some_and(|d| d.memory.is_some()) {
            // Erinnerungen haben eine eigene Dauer, sie steht im Konto auf dem Server.
            let prefs = self.store.get("users/me/preferences");
            let seconds = prefs.and_then(|p| p["memories"]["duration"].as_u64());
            options.seconds = seconds.map_or(options.seconds, |s| s as u32);
            (options.order, options.repeat) = (config::Order::Forward, false);
        }
        let timeline = match &mut self.detailed {
            Some(d) => &mut d.timeline,
            None => &mut self.timeline,
        };
        let (action, photo) = CentralPanel::no_frame()
            .show(ui, |ui| {
                viewer.show(ui, frame, &self.backend, timeline, &mut self.images, &options, stack.as_deref())
            })
            .inner;
        if photo.is_none() && viewer.at(timeline).is_none() {
            return ui.ctx().request_repaint();
        }
        if std::mem::take(&mut viewer.settings_wanted) {
            let options = slideshow::Options(self.config.slideshow.clone());
            self.window_count += 1;
            self.windows.push(Window { id: self.window_count, view: Box::new(options), busy: false });
        }
        match action {
            Action::None => {}
            Action::ToggleInfo => self.toggle_info(),
            Action::Fullscreen => toggle_fullscreen(ui.ctx()),
            Action::Close => {
                if let Some(at) = viewer.at(timeline) {
                    timeline.reveal(at);
                }
                return ui.ctx().request_repaint();
            }
            Action::Slideshow => viewer.start_slideshow(),
            Action::Comments => self.comments_open = !self.comments_open,
            Action::More(what) => {
                if let Some(photo) = photo {
                    self.more(what, photo, scope, stack.as_deref());
                }
            }
            Action::Edit(edit) => self.edit_assets(photo.as_slice(), edit),
            Action::DeleteForever => self.popup = photo.map(|p| Popup::DeleteForever(vec![p])),
            Action::AddToAlbum => {
                self.popup = photo.map(|p| Popup::PickAlbum(vec![p], AlbumPicker::default()));
            }
            Action::Download => {
                self.say("Wird heruntergeladen …");
                self.backend.download(photo.iter().map(|p| p.id).collect());
            }
        }
        self.viewer = Some(viewer);
        match request {
            Some(info::Request::Dialog(dialog)) => self.dialog = Some(*dialog),
            Some(info::Request::OpenPerson(id)) => {
                if self.page == Page::Locked {
                    self.go_to(Page::Photos);
                }
                self.open_person(id);
            }
            None => {}
        }
    }

    /// Menü „Mehr“ in der Vollansicht.
    fn more(&mut self, what: More, photo: Photo, scope: Scope, stack: Option<&Value>) {
        let id = photo.id;
        let stack_id = stack.and_then(|s| s.text("id").parse::<Uuid>().ok());
        let view: Box<dyn View> = match what {
            More::Editor => Box::new(editor::Editor::new(photo)),
            More::Link => Box::new(social::LinkWindow::photos(vec![id])),
            More::Tags => Box::new(edit::TagWindow::new(vec![photo])),
            More::Date | More::Place => {
                // Zeitzone und Ort stehen in den Angaben zum Foto.
                let asset = self.store.get(&format!("assets/{id}"));
                let asset: Option<immich_api::types::Asset> =
                    asset.and_then(|a| serde_json::from_value((*a).clone()).ok());
                if what == More::Date {
                    Box::new(edit::DateWindow::new(vec![photo], asset.as_ref()))
                } else {
                    let exif = asset.and_then(|a| a.exif_info);
                    let at = exif.and_then(|e| e.latitude.zip(e.longitude));
                    Box::new(edit::PlaceWindow::new(vec![photo], at))
                }
            }
            More::Cover => {
                if let Scope::Album(album) = scope {
                    self.set_cover(album, id);
                }
                return;
            }
            More::StackTop | More::StackOut | More::Unstack => {
                let Some(stack) = stack_id else { return self.say("Der Stapel lädt noch.") };
                let call = match what {
                    More::Unstack => edit::unstack(stack),
                    More::StackTop => Call::patch(format!("stacks/{stack}"), json!({ "primaryAssetId": id }))
                        .say("Liegt jetzt oben."),
                    _ => Call::delete(format!("stacks/{stack}/assets/{id}")).say("Aus dem Stapel genommen."),
                };
                self.store.call(call.what("Stapel").then(|app, _| app.photos_changed()));
                return;
            }
        };
        self.open_window(view);
    }

    fn show_windows(&mut self, ctx: &egui::Context) {
        let mut windows = std::mem::take(&mut self.windows);
        let Some(mut window) = windows.pop() else { return };
        // Nur das oberste Fenster ist zu sehen; die darunter warten.
        self.windows = windows;
        let before = self.windows.len();
        let mut later = Vec::new();
        let close = self.with_cx(|_, cx| {
            let close = window.show(ctx, cx);
            later = std::mem::take(&mut cx.later);
            close
        });
        if !close {
            self.windows.insert(before, window);
        }
        for f in later {
            f(self);
        }
    }

    fn person_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.dialog else { return };
        let people: &[Person] = self.data.people.as_deref().unwrap_or_default();
        match dialog.show(ctx, &mut self.images, people) {
            None => {}
            Some(Outcome::Close) => self.dialog = None,
            Some(Outcome::Do(edit)) => {
                self.dialog = None;
                self.backend.edit(edit);
            }
        }
    }

    fn show_popup(&mut self, ctx: &egui::Context) {
        let Some(mut popup) = self.popup.take() else { return };
        let (title, text, yes, danger) = match &mut popup {
            Popup::PickAlbum(photos, picker) => {
                match picker.show(ctx, &mut self.images, &self.data) {
                    None => self.popup = Some(popup),
                    Some(Picked::Cancel) => {}
                    Some(Picked::Existing(id)) => {
                        let photos = std::mem::take(photos);
                        self.edit_assets(&photos, AssetEdit::AddToAlbum(id));
                    }
                    Some(Picked::New(name)) => {
                        let ids: Vec<Uuid> = photos.iter().map(|p| p.id).collect();
                        self.shown().clear_selection();
                        self.create_album(name, ids);
                    }
                }
                return;
            }
            Popup::AlbumName(id, name) => {
                let title = if id.is_some() { "Album umbenennen" } else { "Album erstellen" };
                match ask_name(ctx, title, name) {
                    None => self.popup = Some(popup),
                    Some(false) => {}
                    Some(true) => {
                        let name = name.trim().to_owned();
                        match *id {
                            None => self.create_album(name, Vec::new()),
                            Some(id) => {
                                let call = move |c: immich_api::Client| async move {
                                    c.rename_album(id, &name).await?;
                                    c.albums().await
                                };
                                self.backend.request("Umbenennen", call, Msg::Albums);
                            }
                        }
                    }
                }
                return;
            }
            Popup::Logout => (
                "Abmelden?".to_owned(),
                "Der lokale Zwischenspeicher wird gelöscht. Deine Fotos auf dem Server bleiben.".to_owned(),
                "Abmelden",
                false,
            ),
            Popup::DeleteForever(photos) => (
                "Endgültig löschen?".to_owned(),
                format!(
                    "{} auf dem Server löschen. Das lässt sich nicht rückgängig machen.",
                    count(photos.len())
                ),
                "Endgültig löschen",
                true,
            ),
            Popup::EmptyTrash => (
                "Papierkorb leeren?".to_owned(),
                "Alles im Papierkorb wird auf dem Server gelöscht. Das lässt sich nicht rückgängig machen."
                    .to_owned(),
                "Papierkorb leeren",
                true,
            ),
            Popup::DeleteAlbum(_, name) => (
                format!("Album „{name}“ löschen?"),
                "Nur das Album verschwindet. Die Fotos darin bleiben erhalten.".to_owned(),
                "Album löschen",
                true,
            ),
        };
        match confirm(ctx, &title, &text, yes, danger) {
            None => self.popup = Some(popup),
            Some(false) => {}
            Some(true) => match popup {
                Popup::Logout => self.logout(),
                Popup::DeleteForever(photos) => self.edit_assets(&photos, AssetEdit::DeleteForever),
                Popup::EmptyTrash => {
                    let call = |c: immich_api::Client| async move { c.empty_trash().await };
                    self.backend.request("Papierkorb", call, |()| Msg::TrashChanged);
                }
                Popup::DeleteAlbum(id, _) => {
                    let call = move |c: immich_api::Client| async move { c.delete_album(id).await };
                    self.backend.request("Album", call, move |()| Msg::AlbumDeleted(id));
                }
                Popup::AlbumName(..) | Popup::PickAlbum(..) => {}
            },
        }
    }

    fn create_album(&self, name: String, ids: Vec<Uuid>) {
        let call = move |c: immich_api::Client| async move { c.create_album(&name, &ids).await };
        self.backend.request("Album", call, Msg::AlbumCreated);
    }

    /// Kurzer Hinweis unten im Fenster.
    fn show_notice(&mut self, ctx: &egui::Context) {
        const TIME: Duration = Duration::from_secs(7);
        let Some(notice) = &self.notice else { return };
        let Some(left) = TIME.checked_sub(notice.since.elapsed()) else {
            self.notice = None;
            return;
        };
        let mut clicked = false;
        egui::Area::new(egui::Id::unique("hinweis"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
            .show(ctx, |ui| {
                Frame::popup(ui.style()).inner_margin(14).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(&notice.text);
                        if let Some((text, _)) = &notice.action {
                            clicked = ui.button(*text).clicked();
                        }
                    });
                });
            });
        ctx.request_repaint_after(left);
        if clicked && let Some((_, action)) = self.notice.take().and_then(|n| n.action) {
            match action {
                NoticeAction::Restore(photos) => self.edit_assets(&photos, AssetEdit::Restore),
                NoticeAction::Reveal(path) => open_in_system(path.as_os_str(), true),
            }
        }
    }
}

/// Sammel-Aktionen im Menü „Mehr“.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bulk {
    Link,
    Tags,
    Stack,
    Date,
    Place,
    Text,
}

impl Bulk {
    const ALL: [(Self, &'static str); 6] = [
        (Self::Link, "Link zum Teilen …"),
        (Self::Tags, "Tags hinzufügen …"),
        (Self::Stack, "Stapeln"),
        (Self::Date, "Datum ändern …"),
        (Self::Place, "Ort ändern …"),
        (Self::Text, "Beschreibung ändern …"),
    ];
}

fn info(data: &Data, page: Page) -> shell::Info<'_> {
    shell::Info {
        me: data.me.as_ref(),
        prefs: &data.prefs,
        live: &data.live,
        notifications: &data.notifications,
        page,
    }
}

/// Rückfrage; `Some(true)` = ja.
fn confirm(ctx: &egui::Context, title: &str, text: &str, yes: &str, danger: bool) -> Option<bool> {
    let response = theme::modal(ctx, egui::Id::unique("frage")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(RichText::new(title).font(theme::medium(18.0)));
        ui.add_space(6.0);
        ui.label(text);
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let button = if danger { theme::danger_button } else { theme::primary_button };
            let yes = button(ui, yes).clicked();
            let no = ui.button("Abbrechen").clicked();
            if yes { Some(true) } else { no.then_some(false) }
        })
        .inner
    });
    response.inner.or(response.should_close().then_some(false))
}

fn ask_name(ctx: &egui::Context, title: &str, name: &mut String) -> Option<bool> {
    let response = theme::modal(ctx, egui::Id::unique("name")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(RichText::new(title).font(theme::medium(18.0)));
        ui.add_space(8.0);
        let field = ui.add(egui::TextEdit::singleline(name).hint_text("Name").desired_width(f32::INFINITY));
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if !field.has_focus() && !enter {
            field.request_focus();
        }
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let ready = !name.trim().is_empty();
            let yes = ui.add_enabled_ui(ready, |ui| theme::primary_button(ui, "Sichern").clicked()).inner;
            let no = ui.button("Abbrechen").clicked();
            if ready && (yes || enter) { Some(true) } else { no.then_some(false) }
        })
        .inner
    });
    response.inner.or(response.should_close().then_some(false))
}

fn count(n: usize) -> String {
    pages::entries(n)
}

fn set_theme(ctx: &egui::Context, dark: Option<bool>) {
    ctx.set_theme(match dark {
        None => egui::ThemePreference::System,
        Some(true) => egui::ThemePreference::Dark,
        Some(false) => egui::ThemePreference::Light,
    });
}

fn toggle_fullscreen(ctx: &egui::Context) {
    let on = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!on));
}

/// `12345` → `12.345`
fn thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(feature = "devtools")]
        self.dev.frame_start(&ctx, frame);
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if focused && !self.backend.focused.swap(focused, Ordering::Relaxed) {
            self.backend.sync_soon();
        }
        self.backend.focused.store(focused, Ordering::Relaxed);

        self.receive(&ctx);
        self.images.begin_frame(&ctx);
        if let Some(login) = &mut self.login {
            let submitted = CentralPanel::default().show(ui, |ui| login.show(ui, &self.config)).inner;
            if let Some((config, secret)) = submitted {
                let cached_for = (self.config.server.clone(), self.config.account.clone());
                self.backend.login(config, secret, cached_for);
            }
        } else if self.viewer.is_some() {
            self.viewer_ui(ui, frame);
        } else {
            self.browse_ui(ui);
        }
        self.person_dialog(&ctx);
        if self.login.is_none() {
            self.uploads.show(&ctx);
            self.drop_files(&ctx);
        }
        self.show_windows(&ctx);
        self.show_popup(&ctx);
        self.show_notice(&ctx);
        self.images.end_frame();
        #[cfg(feature = "devtools")]
        self.dev.frame_end(&ctx, &self.images);
        #[cfg(feature = "devtools")]
        if let Some(name) = self.dev.page.take() {
            use Page as P;
            let pages = [
                P::Photos,
                P::Explore,
                P::Map,
                P::People,
                P::Recent,
                P::Sharing,
                P::Favorites,
                P::Albums,
                P::Utilities,
                P::Archive,
                P::Locked,
                P::Trash,
                P::Settings,
                P::Admin,
                P::Duplicates,
                P::Geo,
                P::Workflows,
                P::Links,
                P::Tags,
                P::Folders,
                P::Memories,
                P::Users,
                P::Libraries,
                P::ServerSettings,
                P::Maintenance,
                P::Backups,
            ];
            if let Some(page) = pages.into_iter().find(|p| format!("{p:?}") == name) {
                self.go_to(page);
            }
        }
    }

    #[cfg(feature = "devtools")]
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.dev.inject(ctx, input);
    }

    fn on_exit(&mut self) {
        self.config.save();
        if let Err(e) = self.backend.cache.maintain() {
            eprintln!("{e}");
        }
    }
}

fn open_in_system(target: &std::ffi::OsStr, reveal: bool) {
    let mut open = std::process::Command::new("/usr/bin/open");
    if reveal {
        open.arg("-R");
    }
    if let Err(e) = open.arg(target).spawn() {
        eprintln!("Öffnen: {e}");
    }
}

/// Lizenztexte aller Bausteine, liegen in der fertigen App.
fn licenses() -> Option<std::path::PathBuf> {
    let file = std::env::current_exe().ok()?.parent()?.join("../Resources/Lizenzen.txt");
    file.canonicalize().ok()
}

fn main() -> eframe::Result {
    #[cfg(feature = "devtools")]
    dev::mark_start();
    let config = Config::load();
    let logged_in = !config.account.is_empty();
    let warm = std::thread::spawn(move || prewarm(logged_in));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Fotofenster für Immich")
            // Leer = Symbol der App behalten, sonst setzt eframe sein eigenes ins Dock.
            .with_icon(egui::IconData::default())
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([640.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native("Fotofenster", options, Box::new(move |cc| Ok(Box::new(App::new(cc, config, warm)?))))
}

#[cfg(test)]
mod tests {
    #[test]
    fn thousands_are_grouped() {
        assert_eq!(super::thousands(7), "7");
        assert_eq!(super::thousands(1234), "1.234");
        assert_eq!(super::thousands(100_000), "100.000");
    }
}
