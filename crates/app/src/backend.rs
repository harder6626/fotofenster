//! Verbindung zwischen Oberfläche und Hintergrund-Aufgaben.

use std::collections::HashSet;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock, mpsc};
use std::time::Duration;

use eframe::egui::{ColorImage, Context};
use immich_api::types::{
    Album, Asset, Counts, ExploreField, Face, LockStatus, Marker, Notification, Person, Preferences, Queue,
    Scope, Search, ServerStats, Session, Storage, User,
};
use immich_api::{Auth, Client};
use immich_cache::{Cache, Month, Photo};
use tokio::runtime::Runtime;
use tokio::sync::Notify;
use tokio::task::AbortHandle;
use uuid::Uuid;

use crate::config::Config;
use crate::images::Key;
use crate::menu::Command;
use crate::people::{Edit, Target};
use crate::sync;

const SYNC_INTERVAL: Duration = Duration::from_secs(30);
/// So oft werden Server-Status und Speicherplatz geprüft, im Hintergrund seltener.
const LIVE_INTERVAL: Duration = Duration::from_secs(5);
const LIVE_BACKGROUND: Duration = Duration::from_secs(60);

pub enum Msg {
    /// Änderung an der Oberfläche, sobald eine Antwort da ist.
    Run(crate::store::Run),
    /// Zugangsdaten sind da (Anmeldung oder Schlüsselbund).
    Ready(Client, Config),
    LoginFailed(String),
    /// Sitzung ungültig: neu anmelden.
    LoggedOut(Option<String>),
    Months(u64, Vec<Month>),
    People(Vec<Person>),
    Markers(Arc<Vec<Marker>>),
    /// Änderung an Personen ist auf dem Server angekommen.
    Edited(Edit),
    /// Hinweis für den Nutzer.
    Notice(String),
    Month {
        view: u64,
        key: String,
        photos: Option<Arc<Vec<Photo>>>,
        fetched: bool,
        still_stale: bool,
    },
    Image(Key, Option<ColorImage>),
    Detail(Uuid, Option<Arc<Detail>>),
    Menu(Command),
    /// Angaben zum eigenen Konto.
    Me(User, Preferences),
    Live(Live),
    Albums(Vec<Album>),
    Partners(Vec<User>),
    Explore(Vec<ExploreField>),
    Found {
        view: u64,
        page: u32,
        photos: Vec<Photo>,
        more: bool,
    },
    Lock(LockStatus),
    /// Fotos wurden auf dem Server geändert.
    AssetsEdited(AssetEdit, HashSet<Uuid>),
    AlbumCreated(Album),
    AlbumDeleted(Uuid),
    TrashChanged,
    Uploaded,
    /// Dateien zum Hochladen ausgewählt.
    Picked(Vec<PathBuf>, Option<Uuid>),
    Saved(PathBuf),
    Notifications(Vec<Notification>),
    Account(Counts, Vec<Session>),
    Admin(ServerStats, Vec<Queue>),
}

/// Laufend aktualisierte Angaben für die Seitenleiste.
#[derive(Debug, Clone, Default)]
pub struct Live {
    pub online: bool,
    pub storage: Option<Storage>,
    pub version: Option<String>,
    pub trash_days: Option<u32>,
    /// Nur für Administratoren bekannt.
    pub backup: Option<bool>,
}

/// Sammel-Aktion für ausgewählte Fotos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetEdit {
    Favorite(bool),
    Archive(bool),
    Lock(bool),
    Trash,
    DeleteForever,
    Restore,
    AddToAlbum(Uuid),
    RemoveFromAlbum(Uuid),
}

/// Angaben zu einem Foto für die Info-Leiste.
pub struct Detail {
    pub asset: Asset,
    pub faces: Vec<Face>,
}

pub struct Backend {
    pub cache: Arc<Cache>,
    pub ctx: Context,
    pub focused: AtomicBool,
    rt: Runtime,
    client: RwLock<Option<Client>>,
    tx: mpsc::Sender<Msg>,
    /// Zählt bei jeder An- und Abmeldung hoch; alte Ergebnisse werden verworfen.
    epoch: AtomicU64,
    sync_now: Notify,
    live_now: Notify,
}

impl Backend {
    pub fn new(ctx: Context, cache: Arc<Cache>) -> (Arc<Self>, mpsc::Receiver<Msg>) {
        let (tx, rx) = mpsc::channel();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .enable_all()
            .build()
            .expect("Hintergrund-Threads starten");
        let backend = Self {
            cache,
            ctx,
            focused: AtomicBool::new(true),
            rt,
            client: RwLock::default(),
            tx,
            epoch: AtomicU64::new(0),
            sync_now: Notify::new(),
            live_now: Notify::new(),
        };
        (Arc::new(backend), rx)
    }

    pub fn send(&self, msg: Msg) {
        let _ = self.tx.send(msg);
        self.ctx.request_repaint();
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    pub fn send_for(&self, epoch: u64, msg: Msg) {
        if self.epoch() == epoch {
            self.send(msg);
        }
    }

    pub fn spawn(&self, f: impl Future<Output = ()> + Send + 'static) -> AbortHandle {
        self.rt.spawn(f).abort_handle()
    }

    pub fn client(&self) -> Option<Client> {
        self.client.read().unwrap().clone()
    }

    pub fn sync_soon(&self) {
        self.sync_now.notify_one();
        self.live_now.notify_one();
    }

    /// Hält Serverstatus, Speicherplatz und Konto aktuell.
    fn watch(self: &Arc<Self>, client: Client, epoch: u64) {
        let this = self.clone();
        self.spawn(async move {
            let mut live = Live::default();
            let mut admin = false;
            while this.epoch() == epoch {
                live.online = client.ping().await.is_ok();
                if live.online {
                    if live.version.is_none() {
                        live.version = client.about().await.ok().map(|a| a.version);
                        live.trash_days = client.server_config().await.ok().map(|c| c.trash_days);
                    }
                    let (me, prefs, storage) =
                        tokio::join!(client.me(), client.preferences(), client.storage());
                    if let Ok(me) = me {
                        admin = me.is_admin;
                        this.send_for(epoch, Msg::Me(me, prefs.unwrap_or_default()));
                    }
                    live.storage = storage.ok().or(live.storage);
                    if admin {
                        live.backup = client.backup_configured().await.ok();
                    }
                }
                this.send_for(epoch, Msg::Live(live.clone()));
                let pause =
                    if this.focused.load(Ordering::Relaxed) { LIVE_INTERVAL } else { LIVE_BACKGROUND };
                let _ = tokio::time::timeout(pause, this.live_now.notified()).await;
            }
        });
    }

    /// Räumt den Bilder-Cache regelmäßig auf.
    pub fn start_maintenance(self: &Arc<Self>) {
        let cache = self.cache.clone();
        self.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(10)).await;
                let cache = cache.clone();
                let done = tokio::task::spawn_blocking(move || cache.maintain()).await;
                if let Ok(Err(e)) = done {
                    eprintln!("{e}");
                }
            }
        });
    }

    /// Beim Start: Zugangsdaten aus dem Schlüsselbund holen, ohne das Fenster aufzuhalten.
    pub fn restore(self: &Arc<Self>, config: Config) {
        let this = self.clone();
        self.rt.spawn_blocking(move || {
            let msg = match config.load_auth() {
                Ok(auth) => match Client::new(&config.server, Some(auth)) {
                    Ok(client) => Msg::Ready(client, config),
                    Err(e) => Msg::LoggedOut(Some(e.to_string())),
                },
                Err(_) => Msg::LoggedOut(Some("Bitte neu anmelden: kein Zugang im Schlüsselbund.".into())),
            };
            this.send(msg);
        });
    }

    /// `cached_for` ist das Konto (Server, E-Mail), zu dem der lokale Cache gehört.
    pub fn login(self: &Arc<Self>, mut config: Config, secret: String, cached_for: (String, String)) {
        let this = self.clone();
        self.spawn(async move {
            let result: Result<_, String> = async {
                let client = Client::new(&config.server, None).map_err(|e| e.to_string())?;
                let auth = if config.api_key_login {
                    Auth::ApiKey(secret.trim().to_owned())
                } else {
                    let res = client.login(config.account.trim(), &secret).await.map_err(|e| match e {
                        immich_api::Error::Unauthorized => "E-Mail oder Passwort ist falsch.".to_owned(),
                        e => e.to_string(),
                    })?;
                    Auth::Session(res.access_token)
                };
                let client = client.with_auth(auth.clone());
                let me = client.me().await.map_err(|e| match e {
                    immich_api::Error::Unauthorized => "Der API-Schlüssel ist ungültig.".to_owned(),
                    e => e.to_string(),
                })?;
                config.account = me.email;
                let stored = config.clone();
                let backend = this.clone();
                let store = move || {
                    // Fotos eines anderen Kontos dürfen nicht auftauchen.
                    if cached_for != (stored.server.clone(), stored.account.clone()) {
                        backend.wipe();
                    }
                    stored.store_auth(&auth)
                };
                tokio::task::spawn_blocking(store)
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| format!("Schlüsselbund: {e}"))?;
                Ok((client, config))
            }
            .await;
            this.send(match result {
                Ok((client, config)) => Msg::Ready(client, config),
                Err(e) => Msg::LoginFailed(e),
            });
        });
    }

    /// Startet den regelmäßigen Abgleich.
    pub fn activate(self: &Arc<Self>, client: Client) {
        *self.client.write().unwrap() = Some(client.clone());
        let epoch = self.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        self.watch(client.clone(), epoch);
        let this = self.clone();
        self.spawn(async move {
            // Mit API-Schlüssel gibt es keine Änderungs-Meldungen: sichtbare Monate einmal prüfen.
            if matches!(client.auth(), Some(Auth::ApiKey(_))) {
                let _ = this.cache.mark_all_stale();
            }
            while this.epoch() == epoch {
                match sync::run(&client, &this.cache).await {
                    Ok(months) => {
                        this.send_for(epoch, Msg::Months(0, months));
                    }
                    Err(sync::Error::Api(immich_api::Error::Unauthorized)) => {
                        let text = "Die Anmeldung ist abgelaufen. Bitte neu anmelden.";
                        this.send_for(epoch, Msg::LoggedOut(Some(text.into())));
                        return;
                    }
                    Err(e) => {
                        eprintln!("Abgleich: {e}");
                        // Die Monatsliste kann trotzdem schon neu sein.
                        if let Ok(months) = this.cache.months() {
                            this.send_for(epoch, Msg::Months(0, months));
                        }
                    }
                }
                loop {
                    let wake = tokio::time::timeout(SYNC_INTERVAL, this.sync_now.notified()).await;
                    if wake.is_ok() || this.focused.load(Ordering::Relaxed) || this.epoch() != epoch {
                        break;
                    }
                }
            }
        });
    }

    /// Meldet ab und löscht alle lokalen Daten.
    pub fn logout(self: &Arc<Self>, config: Config) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        self.sync_soon();
        let client = self.client.write().unwrap().take();
        let this = self.clone();
        self.spawn(async move {
            // Zuerst lokal löschen, das geht auch ohne Netz.
            let _ = tokio::task::spawn_blocking(move || {
                config.delete_auth();
                this.wipe();
            })
            .await;
            // API-Schlüssel gehören nicht der App, die bleiben auf dem Server bestehen.
            if let Some(client) = client
                && matches!(client.auth(), Some(Auth::Session(_)))
                && let Err(e) = client.logout().await
            {
                eprintln!("Abmelden: {e}");
            }
        });
    }

    /// Löscht alle lokal gespeicherten Fotos, Metadaten und Karten.
    fn wipe(&self) {
        if let Err(e) = self.cache.clear() {
            eprintln!("{e}");
        }
        let _ = std::fs::remove_dir_all(crate::config::cache_dir().join("karten"));
    }

    pub fn forget_client(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        *self.client.write().unwrap() = None;
    }

    /// Lädt einen Monat aus dem Cache oder vom Server (`fetch`).
    pub fn load_month(self: &Arc<Self>, view: u64, scope: Scope, month: &Month, fetch: bool) -> AbortHandle {
        let this = self.clone();
        let (key, seen, epoch) = (month.key.clone(), month.stale, self.epoch());
        self.spawn(async move {
            let (photos, still_stale) = if scope != Scope::All {
                // Gefilterte Ansichten kommen immer frisch vom Server.
                let photos = match this.client() {
                    Some(client) => client.time_bucket(scope, &key).await,
                    None => return,
                };
                (
                    photos
                        .map(|b| sync::photos_for(scope, b))
                        .map_err(|e| eprintln!("Monat {key}: {e}"))
                        .ok(),
                    false,
                )
            } else if fetch {
                match this.client() {
                    Some(client) => match sync::fetch_month(&client, &this.cache, &key, seen).await {
                        Ok((photos, stale)) => (Some(photos), stale),
                        Err(e) => {
                            eprintln!("Monat {key}: {e}");
                            (None, true)
                        }
                    },
                    None => (None, true),
                }
            } else {
                (this.cache.month(&key).ok().flatten(), false)
            };
            let photos = photos.map(Arc::new);
            this.send_for(epoch, Msg::Month { view, key, photos, fetched: fetch, still_stale });
        })
    }

    pub fn load_detail(self: &Arc<Self>, id: Uuid) -> Option<AbortHandle> {
        let client = self.client()?;
        let this = self.clone();
        let epoch = self.epoch();
        Some(self.spawn(async move {
            let (asset, faces) = tokio::join!(client.asset(id), client.faces(id));
            let asset = asset.map_err(|e| eprintln!("Details: {e}")).ok();
            // Bei Fotos anderer Nutzer gibt es evtl. keine Gesichter; der Rest soll trotzdem erscheinen.
            let faces = faces.unwrap_or_default();
            this.send_for(epoch, Msg::Detail(id, asset.map(|asset| Arc::new(Detail { asset, faces }))));
        }))
    }

    /// Holt etwas vom Server; `msg` bekommt auch Fehler.
    pub fn fetch<T: Send + 'static, F: Future<Output = immich_api::Result<T>> + Send>(
        self: &Arc<Self>,
        call: impl FnOnce(Client) -> F + Send + 'static,
        msg: impl FnOnce(immich_api::Result<T>) -> Msg + Send + 'static,
    ) {
        let Some(client) = self.client() else { return };
        let this = self.clone();
        let epoch = self.epoch();
        self.spawn(async move {
            let result = call(client).await;
            this.send_for(epoch, msg(result));
        });
    }

    /// Holt etwas vom Server und meldet das Ergebnis oder einen verständlichen Fehler.
    pub fn request<T: Send + 'static, F: Future<Output = immich_api::Result<T>> + Send>(
        self: &Arc<Self>,
        what: &'static str,
        call: impl FnOnce(Client) -> F + Send + 'static,
        msg: impl FnOnce(T) -> Msg + Send + 'static,
    ) {
        self.fetch(call, move |result| match result {
            Ok(value) => msg(value),
            Err(e) => Msg::Notice(format!("{what}: {e}")),
        });
    }

    pub fn load_people(self: &Arc<Self>) {
        self.request("Personen", |c: Client| async move { c.people().await }, Msg::People);
    }

    pub fn load_markers(self: &Arc<Self>) {
        self.request("Orte", |c: Client| async move { c.map_markers().await }, |m| Msg::Markers(Arc::new(m)));
    }

    /// Monatsliste einer gefilterten Ansicht.
    pub fn load_scope(self: &Arc<Self>, view: u64, scope: Scope) {
        let months = move |list: Vec<immich_api::types::TimeBucket>| {
            let month = |b: immich_api::types::TimeBucket| Month {
                key: b.time_bucket,
                count: b.count,
                cached: false,
                stale: 0,
            };
            Msg::Months(view, list.into_iter().map(month).collect())
        };
        self.request("Fotos", move |c: Client| async move { c.time_buckets(scope).await }, months);
    }

    pub fn load_albums(self: &Arc<Self>) {
        self.request("Alben", |c: Client| async move { c.albums().await }, Msg::Albums);
    }

    pub fn load_partners(self: &Arc<Self>) {
        self.request("Partner", |c: Client| async move { c.partners().await }, Msg::Partners);
    }

    pub fn load_explore(self: &Arc<Self>) {
        self.request("Erkunden", |c: Client| async move { c.explore().await }, Msg::Explore);
    }

    pub fn load_lock(self: &Arc<Self>) {
        self.request("Gesperrter Ordner", |c: Client| async move { c.lock_status().await }, Msg::Lock);
    }

    pub fn load_notifications(self: &Arc<Self>) {
        self.request(
            "Benachrichtigungen",
            |c: Client| async move { c.notifications().await },
            Msg::Notifications,
        );
    }

    pub fn load_account(self: &Arc<Self>) {
        let call = |c: Client| async move { Ok((c.my_counts().await?, c.sessions().await?)) };
        self.request("Konto", call, |(counts, sessions)| Msg::Account(counts, sessions));
    }

    pub fn load_admin(self: &Arc<Self>) {
        let call = |c: Client| async move { Ok((c.server_stats().await?, c.queues().await?)) };
        self.request("Verwaltung", call, |(stats, queues)| Msg::Admin(stats, queues));
    }

    /// Schaltet den gesperrten Ordner frei; beim ersten Mal wird die PIN angelegt.
    pub fn unlock(self: &Arc<Self>, pin: String, create: bool) {
        let call = move |c: Client| async move {
            if create {
                c.create_pin(&pin).await?;
            }
            c.unlock(&pin).await?;
            c.lock_status().await
        };
        self.request("PIN-Code", call, Msg::Lock);
    }

    /// Sperrt den Ordner wieder, ohne Rückmeldung.
    pub fn lock(self: &Arc<Self>) {
        if let Some(client) = self.client() {
            self.spawn(async move {
                if let Err(e) = client.lock().await {
                    eprintln!("Sperren: {e}");
                }
            });
        }
    }

    pub fn search(self: &Arc<Self>, view: u64, search: Search, page: u32) {
        let call = move |c: Client| async move { c.search(&search, page).await };
        self.request("Suche", call, move |found| Msg::Found {
            view,
            page,
            more: found.next_page.is_some(),
            photos: found.items.iter().map(sync::photo_from).collect(),
        });
    }

    /// Führt eine Sammel-Aktion aus und merkt betroffene Monate zum Neuladen vor.
    pub fn edit_assets(self: &Arc<Self>, photos: &[Photo], edit: AssetEdit) {
        let ids: Vec<Uuid> = photos.iter().map(|p| p.id).collect();
        let months: HashSet<String> = photos.iter().map(|p| crate::dates::month_key(p.local_time)).collect();
        let this = self.clone();
        let (done, all) = (edit.clone(), ids.iter().copied().collect());
        let call = move |c: Client| async move {
            // Der Server nimmt nicht beliebig viele auf einmal.
            for ids in ids.chunks(500) {
                match &edit {
                    AssetEdit::Favorite(on) => c.set_favorite(ids, *on).await?,
                    AssetEdit::Archive(on) => {
                        c.set_visibility(ids, if *on { "archive" } else { "timeline" }).await?;
                    }
                    AssetEdit::Lock(on) => {
                        c.set_visibility(ids, if *on { "locked" } else { "timeline" }).await?;
                    }
                    AssetEdit::Trash => c.delete_assets(ids, false).await?,
                    AssetEdit::DeleteForever => c.delete_assets(ids, true).await?,
                    AssetEdit::Restore => c.restore_assets(ids).await?,
                    AssetEdit::AddToAlbum(album) => c.add_to_album(*album, ids).await?,
                    AssetEdit::RemoveFromAlbum(album) => c.remove_from_album(*album, ids).await?,
                }
            }
            if let Err(e) = this.cache.mark_stale(months.iter().map(String::as_str)) {
                eprintln!("{e}");
            }
            if matches!(edit, AssetEdit::Lock(true) | AssetEdit::DeleteForever) {
                let ids = ids.iter().map(Uuid::to_string).collect();
                if let Err(e) = this.cache.remove_photos(&ids) {
                    eprintln!("{e}");
                }
            }
            this.sync_soon();
            Ok(())
        };
        self.request("Nicht geändert", call, |()| Msg::AssetsEdited(done, all));
    }

    /// Speichert Originale im Ordner „Downloads“, mehrere als ZIP.
    pub fn download(self: &Arc<Self>, ids: Vec<Uuid>) {
        let call = move |c: Client| async move {
            let dir = crate::config::downloads_dir();
            if let [id] = ids[..] {
                let asset = c.asset(id).await?;
                // Nur der Dateiname, falls der Server einen Pfad nennt.
                let name = std::path::Path::new(&asset.original_file_name).file_name();
                let to = free_name(&dir, &name.unwrap_or(std::ffi::OsStr::new("Foto")).to_string_lossy());
                c.download_original(id, &to).await?;
                return Ok(to);
            }
            let to = free_name(&dir, "Immich.zip");
            c.download_zip(&ids, &to).await?;
            Ok(to)
        };
        self.request("Herunterladen", call, Msg::Saved);
    }

    /// Speichert eine Datei der Verwaltung im Ordner „Downloads“.
    pub fn save(self: &Arc<Self>, path: String, name: String) {
        let call = move |c: Client| async move {
            let name = std::path::Path::new(&name).file_name().unwrap_or_default();
            let to = free_name(&crate::config::downloads_dir(), &name.to_string_lossy());
            c.save(&path, &to).await?;
            Ok(to)
        };
        self.request("Herunterladen", call, Msg::Saved);
    }

    /// Wartet, bis der Server ein bearbeitetes Bild neu berechnet hat.
    pub fn await_edit(self: &Arc<Self>, id: Uuid, before: Vec<u8>) {
        let call = move |c: Client| async move {
            for _ in 0..40 {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if sync::photo_from(&c.asset(id).await?).thumbhash != before {
                    break;
                }
            }
            Ok(())
        };
        self.request("Bearbeiten", call, |()| Msg::Run(Box::new(crate::App::photos_changed)));
    }

    pub fn edit(self: &Arc<Self>, edit: Edit) {
        let done = edit.clone();
        let call = move |c: Client| async move {
            match edit {
                Edit::Change { id, change } => c.update_person(id, &change).await.map(drop),
                Edit::Merge { keep, others } => c.merge_people(keep, &others).await,
                Edit::Assign { face, to } => {
                    let person = match to {
                        Target::Existing(id) => id,
                        Target::New(name) => c.create_person(&name).await?.id,
                    };
                    c.assign_face(face, person).await
                }
            }
        };
        self.request("Nicht gespeichert", call, |()| Msg::Edited(done));
    }
}

/// Hängt eine Nummer an, statt eine vorhandene Datei zu überschreiben.
fn free_name(dir: &std::path::Path, name: &str) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    let mut path = dir.join(name);
    for n in 2.. {
        if !path.exists() {
            break;
        }
        path = dir.join(format!("{stem} {n}{ext}"));
    }
    path
}

#[cfg(test)]
mod tests {
    #[test]
    fn downloads_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(super::free_name(dir.path(), "a.jpg"), dir.path().join("a.jpg"));
        std::fs::write(dir.path().join("a.jpg"), b"").unwrap();
        assert_eq!(super::free_name(dir.path(), "a.jpg"), dir.path().join("a 2.jpg"));
    }
}
