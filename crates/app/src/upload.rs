//! Hochladen: prüfen, ob der Server die Datei schon hat, dann mit Fortschritt senden.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use eframe::egui::{self, Align2, Context, Frame, ProgressBar, RichText, ScrollArea, vec2};
use immich_api::Client;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use uuid::Uuid;

use crate::backend::{Backend, Msg};
use crate::config::{self, Watch};
use crate::dates;
use crate::theme::{self, icon};

const PARALLEL: usize = 3;
/// So oft wird der überwachte Ordner durchgesehen.
const LOOK: Duration = Duration::from_secs(15);
/// Nach einem Fehler, z. B. ohne Internet, neuer Versuch.
const AGAIN: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Waiting,
    Checking,
    Sending,
    Done,
    /// War schon auf dem Server.
    Known,
    Failed(String),
}

struct Item {
    path: PathBuf,
    size: u64,
    sent: Arc<AtomicU64>,
    state: State,
    album: Option<Uuid>,
    /// Aus dem überwachten Ordner: Merkzeichen für die Liste erledigter Dateien.
    mark: Option<String>,
}

/// Schon hochgeladene Dateien des überwachten Ordners. So kommt ein Foto nicht wieder,
/// das in Immich gelöscht wurde, aber noch im Ordner liegt.
#[derive(Default, Serialize, Deserialize)]
struct Seen {
    owner: String,
    marks: HashSet<String>,
    #[serde(skip)]
    changed: bool,
}

impl Seen {
    fn load(file: &Path, owner: &str) -> Self {
        let seen: Self =
            std::fs::read(file).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
        if seen.owner == owner { seen } else { Self { owner: owner.to_owned(), ..Self::default() } }
    }

    fn save(&mut self, file: &Path) {
        if std::mem::take(&mut self.changed)
            && let Ok(json) = serde_json::to_vec(self)
            && let Err(e) = std::fs::write(file, json)
        {
            eprintln!("{}: {e}", file.display());
        }
    }
}

#[derive(Default)]
struct Shared {
    seen: Mutex<Seen>,
    items: Mutex<Vec<Item>>,
    paused: AtomicBool,
    workers: AtomicUsize,
}

pub struct Uploads {
    backend: Arc<Backend>,
    shared: Arc<Shared>,
    watch: Option<tokio::task::AbortHandle>,
}

impl Uploads {
    pub fn new(backend: Arc<Backend>) -> Self {
        Self { backend, shared: Arc::default(), watch: None }
    }

    /// Lädt neue Dateien aus diesem Ordner von selbst hoch, solange die App läuft.
    pub fn watch(&mut self, watch: Option<&Watch>) {
        if let Some(old) = self.watch.take() {
            old.abort();
        }
        // Wartendes aus dem alten Ordner nicht mehr anfangen.
        self.shared.items.lock().unwrap().retain(|i| i.mark.is_none() || i.state != State::Waiting);
        let Some(watch) = watch else { return };
        let file = config::watch_file();
        *self.shared.seen.lock().unwrap() = Seen::load(&file, &watch.owner);
        let job = follow(self.backend.clone(), self.shared.clone(), watch.folder.clone(), file);
        self.watch = Some(self.backend.spawn(job));
    }

    /// Nimmt Dateien und ganze Ordner an.
    pub fn add(&mut self, paths: Vec<PathBuf>, album: Option<Uuid>) {
        let Some(client) = self.backend.client() else { return };
        let (backend, shared, epoch) = (self.backend.clone(), self.shared.clone(), self.backend.epoch());
        self.backend.spawn(async move {
            let types = match client.media_types().await {
                Ok(t) => t.image.into_iter().chain(t.video).collect::<HashSet<String>>(),
                Err(e) => return backend.send_for(epoch, Msg::Notice(format!("Hochladen: {e}"))),
            };
            let found = tokio::task::spawn_blocking(move || collect(paths, &types)).await;
            let Ok((files, skipped)) = found else { return };
            if skipped > 0 {
                let text = format!("Übersprungen, weil kein Foto oder Video: {skipped}");
                backend.send_for(epoch, Msg::Notice(text));
            }
            if backend.epoch() != epoch {
                return;
            }
            shared.items.lock().unwrap().extend(files.into_iter().map(|(path, size)| Item {
                path,
                size,
                sent: Arc::default(),
                state: State::Waiting,
                album,
                mark: None,
            }));
            start(&backend, &shared, &client, epoch);
        });
    }

    /// Nach dem Abmelden: nichts mehr anfangen.
    pub fn clear(&mut self) {
        if let Some(watch) = self.watch.take() {
            watch.abort();
        }
        self.shared.items.lock().unwrap().clear();
        self.shared = Arc::default();
    }

    /// Fortschritts-Fenster unten rechts.
    pub fn show(&mut self, ctx: &Context) {
        let mut items = self.shared.items.lock().unwrap();
        if items.is_empty() {
            return;
        }
        let paused = self.shared.paused.load(Ordering::Relaxed);
        let count = |f: fn(&State) -> bool| items.iter().filter(|i| f(&i.state)).count();
        let open = count(|s| matches!(s, State::Waiting | State::Checking | State::Sending));
        let (known, failed) = (count(|s| *s == State::Known), count(|s| matches!(s, State::Failed(_))));
        let done = count(|s| *s == State::Done);
        let total: u64 = items.iter().map(|i| i.size).sum();
        let sent: u64 = items
            .iter()
            .map(|i| match i.state {
                State::Done | State::Known | State::Failed(_) => i.size,
                _ => i.sent.load(Ordering::Relaxed).min(i.size),
            })
            .sum();
        let (mut close, mut retry, mut toggle) = (false, false, false);
        egui::Area::new(egui::Id::unique("hochladen"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -20.0))
            .show(ctx, |ui| {
                Frame::popup(ui.style()).inner_margin(16).show(ui, |ui| {
                    ui.set_width(330.0);
                    ui.horizontal(|ui| {
                        let title = match (open, paused) {
                            (0, _) => "Hochladen fertig".to_owned(),
                            (n, true) => format!("Angehalten, noch {n}"),
                            (n, false) => format!("Lädt hoch, noch {n}"),
                        };
                        ui.label(RichText::new(title).font(theme::medium(15.0)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if open == 0 {
                                close = theme::icon_button(ui, icon::CLOSE, "Schließen").clicked();
                            } else {
                                let (sign, text) = if paused {
                                    (icon::PLAY, "Fortsetzen")
                                } else {
                                    (icon::PAUSE, "Anhalten (laufende Dateien werden noch fertig)")
                                };
                                toggle = theme::icon_button(ui, sign, text).clicked();
                                let stop = "Wartende Dateien nicht mehr hochladen";
                                close = theme::icon_button(ui, icon::CLOSE, stop).clicked();
                            }
                        });
                    });
                    ui.add(ProgressBar::new(sent as f32 / total.max(1) as f32).desired_height(8.0));
                    ui.label(
                        RichText::new(format!("{done} neu · {known} schon vorhanden · {failed} Fehler"))
                            .weak(),
                    );
                    let shown: Vec<&Item> =
                        items.iter().filter(|i| !matches!(i.state, State::Done | State::Known)).collect();
                    ScrollArea::vertical().max_height(150.0).show_rows(ui, 20.0, shown.len(), |ui, rows| {
                        for item in &shown[rows] {
                            row(ui, item);
                        }
                    });
                    if failed > 0 {
                        retry = ui.button("Fehlgeschlagene erneut versuchen").clicked();
                    }
                });
            });
        if toggle {
            self.shared.paused.store(!paused, Ordering::Relaxed);
        }
        if close {
            if open == 0 {
                items.clear();
            } else {
                items.retain(|i| i.state != State::Waiting);
            }
        }
        if retry {
            for item in items.iter_mut().filter(|i| matches!(i.state, State::Failed(_))) {
                item.sent.store(0, Ordering::Relaxed);
                item.state = State::Waiting;
            }
        }
        let waiting = items.iter().any(|i| i.state == State::Waiting);
        drop(items);
        if waiting
            && (toggle || retry)
            && let Some(client) = self.backend.client()
        {
            start(&self.backend, &self.shared, &client, self.backend.epoch());
        }
    }
}

fn row(ui: &mut egui::Ui, item: &Item) {
    let name = item.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    ui.horizontal(|ui| {
        ui.set_height(20.0);
        let text = match &item.state {
            State::Waiting => "wartet".to_owned(),
            State::Checking => "wird geprüft".to_owned(),
            State::Sending => {
                format!("{} %", item.sent.load(Ordering::Relaxed) * 100 / item.size.max(1))
            }
            State::Done | State::Known => String::new(),
            State::Failed(_) => "Fehler".to_owned(),
        };
        ui.add_sized([230.0, 20.0], egui::Label::new(name).truncate());
        let label = ui.label(RichText::new(text).weak());
        if let State::Failed(e) = &item.state {
            label.on_hover_text(e);
        }
    });
}

async fn follow(backend: Arc<Backend>, shared: Arc<Shared>, folder: PathBuf, file: PathBuf) {
    let epoch = backend.epoch();
    let mut types: Option<HashSet<String>> = None;
    let mut before = HashSet::new();
    let mut tried: HashMap<String, Instant> = HashMap::new();
    while backend.epoch() == epoch {
        let Some(client) = backend.client() else { return };
        if types.is_none()
            && let Ok(t) = client.media_types().await
        {
            types = Some(t.image.into_iter().chain(t.video).collect());
        }
        if let Some(types) = types.clone() {
            let folder = folder.clone();
            let found = tokio::task::spawn_blocking(move || {
                let files = collect(vec![folder], &types).0;
                files.into_iter().map(|(path, size)| (mark(&path, size), path, size)).collect::<Vec<_>>()
            });
            let Ok(found) = found.await else { return };
            tried.retain(|_, at| at.elapsed() < AGAIN);
            let mut items = shared.items.lock().unwrap();
            let seen = shared.seen.lock().unwrap();
            let marks: HashSet<String> = found.iter().map(|f| f.0.clone()).collect();
            let mut new = 0;
            for (mark, path, size) in found {
                // Erst nehmen, wenn sich die Datei nicht mehr ändert, also fertig kopiert ist.
                let ready =
                    before.contains(&mark) && !seen.marks.contains(&mark) && !tried.contains_key(&mark);
                if !ready {
                    continue;
                }
                items.retain(|i| i.path != path || !matches!(i.state, State::Failed(_)));
                if items.iter().any(|i| i.path == path && i.state != State::Done && i.state != State::Known) {
                    continue;
                }
                tried.insert(mark.clone(), Instant::now());
                let (sent, state) = (Arc::default(), State::Waiting);
                items.push(Item { path, size, sent, state, album: None, mark: Some(mark) });
                new += 1;
            }
            drop((items, seen));
            before = marks;
            if new > 0 {
                start(&backend, &shared, &client, epoch);
                backend.ctx.request_repaint();
            }
        }
        shared.seen.lock().unwrap().save(&file);
        tokio::time::sleep(LOOK).await;
    }
}

/// Erkennt eine Datei wieder; nach einer Änderung gilt sie als neu.
fn mark(path: &Path, size: u64) -> String {
    let time = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let time = time.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    format!("{}|{size}|{time}", path.display())
}

fn start(backend: &Arc<Backend>, shared: &Arc<Shared>, client: &Client, epoch: u64) {
    while shared.workers.load(Ordering::SeqCst) < PARALLEL {
        shared.workers.fetch_add(1, Ordering::SeqCst);
        let (backend, shared, client) = (backend.clone(), shared.clone(), client.clone());
        let b = backend.clone();
        b.spawn(async move {
            while let Some(i) = next(&shared).filter(|_| backend.epoch() == epoch) {
                let result = one(&backend, &shared, &client, i.clone()).await;
                finish(&shared, &i, result);
                backend.ctx.request_repaint();
            }
            if shared.workers.fetch_sub(1, Ordering::SeqCst) == 1 {
                backend.sync_soon();
                backend.send_for(epoch, Msg::Uploaded);
            }
        });
    }
}

fn next(shared: &Shared) -> Option<PathBuf> {
    if shared.paused.load(Ordering::Relaxed) {
        return None;
    }
    let mut items = shared.items.lock().unwrap();
    let item = items.iter_mut().find(|i| i.state == State::Waiting)?;
    item.state = State::Checking;
    Some(item.path.clone())
}

fn finish(shared: &Shared, path: &Path, result: Result<State, String>) {
    let mut items = shared.items.lock().unwrap();
    if let Some(item) = busy(&mut items, path) {
        item.state = result.unwrap_or_else(State::Failed);
        if matches!(item.state, State::Done | State::Known)
            && let Some(mark) = item.mark.clone()
        {
            let mut seen = shared.seen.lock().unwrap();
            seen.changed |= seen.marks.insert(mark);
        }
    }
}

fn busy<'a>(items: &'a mut [Item], path: &Path) -> Option<&'a mut Item> {
    items.iter_mut().find(|i| i.path == path && matches!(i.state, State::Checking | State::Sending))
}

async fn one(
    backend: &Arc<Backend>,
    shared: &Arc<Shared>,
    client: &Client,
    path: PathBuf,
) -> Result<State, String> {
    let hashed = path.clone();
    let (checksum, modified) = tokio::task::spawn_blocking(move || hash(&hashed))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let check = client.check_upload(&checksum).await.map_err(|e| e.to_string())?;
    let Some((sent, album)) = busy(&mut shared.items.lock().unwrap(), &path).map(|i| {
        i.state = State::Sending;
        (i.sent.clone(), i.album)
    }) else {
        return Ok(State::Done);
    };
    let (id, state) = if check.action == "reject" {
        match check.asset_id {
            Some(id) => (id, State::Known),
            None => return Err("Dieses Format kennt der Server nicht.".into()),
        }
    } else {
        let ctx = backend.ctx.clone();
        let progress = move |n| {
            sent.fetch_add(n, Ordering::Relaxed);
            ctx.request_repaint_after(Duration::from_millis(100));
        };
        let res = client.upload(&path, &checksum, &modified, progress).await.map_err(|e| e.to_string())?;
        (res.id, if res.status == "duplicate" { State::Known } else { State::Done })
    };
    if let Some(album) = album {
        client
            .add_to_album(album, &[id])
            .await
            .map_err(|e| format!("Hochgeladen, aber nicht im Album: {e}"))?;
    }
    Ok(state)
}

/// SHA-1 (Base64) und Änderungszeit.
fn hash(path: &Path) -> std::io::Result<(String, String)> {
    let mut file = std::fs::File::open(path)?;
    let modified = file.metadata()?.modified()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut sha = Sha1::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        match file.read(&mut buf)? {
            0 => break,
            n => sha.update(&buf[..n]),
        }
    }
    Ok((BASE64_STANDARD.encode(sha.finalize()), dates::iso_utc(modified)))
}

/// Alle passenden Dateien mit Größe, auch aus Unterordnern, und die Zahl der übersprungenen.
fn collect(mut paths: Vec<PathBuf>, types: &HashSet<String>) -> (Vec<(PathBuf, u64)>, usize) {
    let (mut files, mut skipped) = (Vec::new(), 0);
    while let Some(path) = paths.pop() {
        // Verknüpfungen nicht folgen, sonst drohen Endlosschleifen.
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        // Mediatheken von Fotos und Programme sind Ordner voller interner Dateien.
        let package = path.extension().is_some_and(|e| e == "photoslibrary" || e == "app");
        if meta.is_dir() && package {
            skipped += 1;
        } else if meta.is_dir() {
            let inside = std::fs::read_dir(&path).into_iter().flatten().flatten();
            let visible = inside.filter(|e| !e.file_name().to_string_lossy().starts_with('.'));
            paths.extend(visible.map(|e| e.path()));
        } else if meta.is_file() {
            let kind = path.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase()));
            if kind.is_some_and(|k| types.contains(&k)) {
                files.push((path, meta.len()));
            } else {
                skipped += 1;
            }
        }
    }
    files.sort();
    (files, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_finished_files_per_account() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ordner.json");
        let mut seen = Seen::load(&file, "a");
        seen.changed = seen.marks.insert("x|1|2".into());
        seen.save(&file);
        assert!(Seen::load(&file, "a").marks.contains("x|1|2"));
        assert!(Seen::load(&file, "b").marks.is_empty());
    }

    #[test]
    fn finds_photos_in_folders() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("urlaub")).unwrap();
        std::fs::create_dir(dir.path().join("M.photoslibrary")).unwrap();
        for name in ["a.JPG", "notiz.txt", ".versteckt.jpg", "urlaub/b.mov", "M.photoslibrary/c.jpg"] {
            std::fs::write(dir.path().join(name), b"abc").unwrap();
        }
        let types = [".jpg", ".mov"].map(str::to_owned).into();
        let (files, skipped) = collect(vec![dir.path().to_owned()], &types);
        assert_eq!((files.len(), skipped), (2, 2));
        let (sum, _) = hash(&files[0].0).unwrap();
        assert_eq!(sum, "qZk+NkcGgWq6PiVxeFDCbJzQ2J0=");
    }
}
