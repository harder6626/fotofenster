//! Nachgebauter Immich-Server mit erfundenen Fotos, nur zum Testen und Messen.

mod check;
mod more;
mod scenes;

use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use image::{ImageFormat, RgbImage};
use serde_json::{Value, json};
use uuid::Uuid;

pub const EMAIL: &str = "test@example.com";
pub const PASSWORD: &str = "test";
pub const TOKEN: &str = "test-sitzung";
pub const API_KEY: &str = "test-schluessel";

const VARIANTS: usize = 48;
const RATIOS: [(u32, u32); 4] = [(4, 3), (3, 4), (16, 9), (1, 1)];

struct Picture {
    thumb: Bytes,
    preview: Bytes,
    hash: String,
    ratio: f64,
}

#[derive(Clone)]
pub struct Asset {
    n: u32,
    month: String,
    day: u32,
    pub favorite: bool,
    /// `timeline`, `archive` oder `locked`
    pub visibility: &'static str,
    pub trashed: bool,
}

impl Asset {
    pub fn id(&self) -> Uuid {
        uuid(self.n)
    }
}

pub fn uuid(n: u32) -> Uuid {
    uuid::Builder::from_random_bytes(
        (u128::from(n).wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_0c5b)).to_be_bytes(),
    )
    .into_uuid()
}

#[derive(Default)]
pub struct Changes {
    /// Noch nicht bestätigte Änderungen für `/sync/stream`.
    pending: Vec<Value>,
    pub reset: bool,
    pub acked: Vec<String>,
}

pub struct Person {
    pub id: Uuid,
    pub name: Option<String>,
    pub birth_date: Option<String>,
    pub hidden: bool,
    version: u32,
}

pub struct People {
    pub list: Vec<Person>,
    /// Von Hand zugeordnete Gesichter (Foto-Nummer → Person).
    assigned: HashMap<u32, Uuid>,
    merged: HashMap<Uuid, Uuid>,
}

impl People {
    fn new() -> Self {
        let names = ["Anna", "Ben", "Clara", "", "David", "", "Ella", "", "", "Felix", "", ""];
        let person = |(i, name): (usize, &&str)| Person {
            id: uuid(20_000_000 + i as u32),
            name: (!name.is_empty()).then(|| (*name).to_owned()),
            birth_date: None,
            hidden: i == 11,
            version: 0,
        };
        Self {
            list: names.iter().enumerate().map(person).collect(),
            assigned: HashMap::new(),
            merged: HashMap::new(),
        }
    }

    /// Jedes fünfte Foto hat ein Gesicht ohne Person.
    fn of(&self, n: u32) -> Option<Uuid> {
        let base = (n % 5 != 4).then(|| uuid(20_000_000 + n % 12));
        let mut id = *self.assigned.get(&n).or(base.as_ref())?;
        while let Some(to) = self.merged.get(&id) {
            id = *to;
        }
        Some(id)
    }

    fn json(&self, id: Uuid) -> Value {
        self.list.iter().find(|p| p.id == id).map_or(Value::Null, |p| {
            json!({ "id": p.id, "name": p.name, "birthDate": p.birth_date, "isHidden": p.hidden,
                "updatedAt": p.version.to_string() })
        })
    }
}

pub struct Album {
    pub id: Uuid,
    pub name: String,
    pub assets: Vec<Uuid>,
    pub cover: Option<Uuid>,
    shared: bool,
}

impl Album {
    fn examples(count: u32) -> Vec<Self> {
        let album = |(i, name): (u32, &str)| {
            let assets: Vec<Uuid> = (0..count.min(400)).filter(|n| n % 7 == i).map(uuid).collect();
            let cover = assets.first().copied();
            Self { id: uuid(40_000_000 + i), name: name.into(), assets, cover, shared: i == 1 }
        };
        (0..).zip(["Sommer am Meer", "Familie", "Wanderungen", "Rezepte"]).map(album).collect()
    }

    fn json(&self) -> Value {
        let mut users = vec![json!({ "user": owner(), "role": "owner" })];
        if self.shared {
            users.push(json!({ "user": partner(), "role": "viewer" }));
        }
        json!({ "id": self.id, "albumName": self.name, "description": null, "shared": self.shared,
            "albumThumbnailAssetId": self.cover, "albumUsers": users, "assetCount": self.assets.len(),
            "updatedAt": "2026-12-01T10:00:00.000Z", "createdAt": "2026-12-01T10:00:00.000Z",
            "startDate": "2026-01-01T10:00:00.000Z", "endDate": "2026-12-01T10:00:00.000Z",
            "hasSharedLink": false, "isActivityEnabled": true, "isPinned": false })
    }
}

fn user() -> Value {
    json!({ "id": uuid(1), "email": EMAIL, "name": "Test Person", "isAdmin": true, "profileImagePath": "x",
        "avatarColor": "blue", "profileChangedAt": "2026-01-01", "quotaSizeInBytes": null,
        "quotaUsageInBytes": 1_000_000 })
}

fn owner() -> Value {
    json!({ "id": uuid(1), "email": EMAIL, "name": "Test Person", "profileImagePath": "x",
        "avatarColor": "blue", "profileChangedAt": "2026-01-01" })
}

fn partner() -> Value {
    json!({ "id": uuid(2), "email": "partner@example.com", "name": "Robin", "profileImagePath": "",
        "avatarColor": "green", "profileChangedAt": "2026-01-01" })
}

const FACE: u32 = 30_000_000;
const CITIES: [(&str, &str, f64, f64); 8] = [
    ("Berlin", "Deutschland", 52.516, 13.377),
    ("Hamburg", "Deutschland", 53.551, 9.993),
    ("München", "Deutschland", 48.137, 11.575),
    ("Wien", "Österreich", 48.208, 16.373),
    ("Rom", "Italien", 41.902, 12.496),
    ("Paris", "Frankreich", 48.857, 2.352),
    ("New York", "USA", 40.713, -74.006),
    ("Tokio", "Japan", 35.676, 139.65),
];

/// Jedes dritte Foto hat einen Ort.
fn place(n: u32) -> Option<(&'static str, &'static str, f64, f64)> {
    if !n.is_multiple_of(3) {
        return None;
    }
    let (city, country, lat, lon) = CITIES[(n / 3 % 8) as usize];
    let jitter = |k: u32| f64::from(n.wrapping_mul(k) % 1000) / 1000.0 * 0.08 - 0.04;
    Some((city, country, lat + jitter(7919), lon + jitter(6007)))
}

pub struct Mock {
    pub assets: Mutex<Vec<Asset>>,
    pub changes: Mutex<Changes>,
    pub bucket_requests: AtomicU32,
    pub people: Mutex<People>,
    pub albums: Mutex<Vec<Album>>,
    /// PIN und ob gerade entsperrt.
    pub pin: Mutex<(Option<String>, bool)>,
    /// Dateiname und Prüfsumme hochgeladener Dateien.
    pub uploads: Mutex<Vec<(String, String, usize)>>,
    /// Was nicht zur API-Beschreibung passt.
    pub violations: Mutex<Vec<String>>,
    lists: Mutex<more::Lists>,
    config: Mutex<Value>,
    backup: Mutex<more::Backup>,
    /// Bearbeitungen je Foto.
    edits: Mutex<HashMap<String, Value>>,
    pictures: &'static [Picture],
    numbers: HashMap<Uuid, u32>,
    video: Option<PathBuf>,
}

fn encode(img: &RgbImage, format: ImageFormat) -> Bytes {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, format).expect("Testbild");
    Bytes::from(out.into_inner())
}

fn portrait(i: usize) -> Response {
    let face = encode(&scenes::face(i, 250), ImageFormat::WebP);
    ([(header::CONTENT_TYPE, "image/webp")], face).into_response()
}

fn picture(i: usize) -> Picture {
    let (rw, rh) = RATIOS[i % RATIOS.len()];
    let paint = |long: u32| {
        let (w, h) = if rw >= rh { (long, long * rh / rw) } else { (long * rw / rh, long) };
        scenes::landscape(i, w, h)
    };
    let small = paint(80);
    let rgba: Vec<u8> = small.pixels().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    let hash = thumbhash::rgba_to_thumb_hash(small.width() as usize, small.height() as usize, &rgba);
    Picture {
        thumb: encode(&paint(330), ImageFormat::WebP),
        preview: encode(&paint(1440), ImageFormat::Jpeg),
        hash: BASE64_STANDARD.encode(hash),
        ratio: f64::from(rw) / f64::from(rh),
    }
}

impl Mock {
    /// `count` Fotos, verteilt auf zwölf Jahre, neueste zuerst.
    pub fn new(count: u32, video: Option<PathBuf>) -> Arc<Self> {
        let per_month = (count / 144).max(1);
        let assets = (0..count)
            .map(|n| {
                let m = n / per_month;
                let (year, month) = (2026 - m / 12, 12 - m % 12);
                let day = 28 - (n % per_month) * 28 / per_month;
                Asset {
                    n,
                    month: format!("{year}-{month:02}"),
                    day,
                    favorite: n % 17 == 0,
                    visibility: "timeline",
                    trashed: false,
                }
            })
            .collect();
        // Nur einmal malen, auch wenn Tests mehrere Server starten.
        static PICTURES: OnceLock<Vec<Picture>> = OnceLock::new();
        let pictures = PICTURES.get_or_init(|| {
            std::thread::scope(|s| {
                let jobs: Vec<_> = (0..VARIANTS).map(|i| s.spawn(move || picture(i))).collect();
                jobs.into_iter().map(|j| j.join().expect("Testbild")).collect()
            })
        });
        Arc::new(Self {
            assets: Mutex::new(assets),
            changes: Mutex::default(),
            bucket_requests: AtomicU32::new(0),
            people: Mutex::new(People::new()),
            albums: Mutex::new(Album::examples(count)),
            pin: Mutex::default(),
            uploads: Mutex::default(),
            violations: Mutex::default(),
            lists: Mutex::new(more::examples()),
            config: Mutex::new(check::sample("AdminConfigDto")),
            backup: Mutex::default(),
            edits: Mutex::default(),
            pictures,
            numbers: (0..count).map(|n| (uuid(n), n)).collect(),
            video,
        })
    }

    fn picture(&self, n: u32) -> &Picture {
        &self.pictures[n as usize * 7 % VARIANTS]
    }

    fn is_video(&self, n: u32) -> bool {
        self.video.is_some() && n % 11 == 3
    }

    fn live(&self, n: u32) -> Option<Uuid> {
        (self.video.is_some() && n % 11 == 5).then(|| uuid(n + 50_000_000))
    }

    /// Simuliert eine Änderung in der Weboberfläche.
    pub fn set_favorite(&self, index: usize, favorite: bool) {
        let asset = {
            let mut assets = self.assets.lock().unwrap();
            assets[index].favorite = favorite;
            assets[index].clone()
        };
        let mut changes = self.changes.lock().unwrap();
        let ack = format!("AssetV2|{}", changes.pending.len());
        changes.pending.push(json!({ "type": "AssetV2", "ack": ack, "data": {
            "id": asset.id(), "thumbhash": self.picture(asset.n).hash,
            "localDateTime": format!("{}-{:02}T12:00:00.000Z", asset.month, asset.day),
            "deletedAt": null, "isFavorite": favorite, "visibility": "timeline", "stackId": null,
        }}));
    }

    pub fn remove(&self, index: usize) -> Uuid {
        self.assets.lock().unwrap().remove(index).id()
    }

    pub async fn serve(self: Arc<Self>, listener: tokio::net::TcpListener) -> std::io::Result<()> {
        let api = Router::new()
            .route("/users/me", get(me).patch(|| async { Json(user()) }))
            .route("/auth/logout", post(|| async { Json(json!({ "successful": true, "redirectUri": "" })) }))
            .route("/timeline/buckets", get(buckets))
            .route("/timeline/bucket", get(bucket))
            .route("/assets/{id}", get(asset).patch(asset))
            .route("/assets/{id}/thumbnail", get(thumbnail))
            .route("/assets/{id}/video/playback", get(video))
            .route("/people", get(people).post(create_person))
            .route("/people/{id}", patch(update_person))
            .route("/people/merge", post(merge_people))
            .route("/people/{id}/thumbnail", get(face))
            .route("/faces", get(faces))
            .route("/faces/{id}", put(assign_face))
            .route("/map/markers", get(markers))
            .merge(web_routes())
            .merge(more::routes())
            .route("/sync/stream", post(sync_stream))
            .route("/sync/ack", post(sync_ack))
            .layer(middleware::from_fn(check_auth))
            .route("/auth/login", post(login))
            .layer(middleware::from_fn_with_state(self.clone(), check::against_spec))
            .layer(axum::extract::DefaultBodyLimit::disable())
            .with_state(self);
        axum::serve(listener, Router::new().nest("/api", api)).await
    }
}

type Shared = State<Arc<Mock>>;

async fn check_auth(req: Request, next: Next) -> Response {
    let (session, key) = {
        let has = |name: &str, value: &str| req.headers().get(name).is_some_and(|v| v == value);
        (has("x-immich-user-token", TOKEN), has("x-api-key", API_KEY))
    };
    // Wie beim echten Server: Abgleich nur mit Sitzung.
    if key && req.uri().path().contains("/sync/") {
        return StatusCode::FORBIDDEN.into_response();
    }
    if session || key { next.run(req).await } else { StatusCode::UNAUTHORIZED.into_response() }
}

async fn login(Json(body): Json<Value>) -> Response {
    if body["email"] != EMAIL || body["password"] != PASSWORD {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let user = json!({ "accessToken": TOKEN, "userId": uuid(1), "userEmail": EMAIL, "name": "Test" });
    (StatusCode::CREATED, Json(user)).into_response()
}

async fn me() -> Json<Value> {
    Json(user())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BucketQuery {
    time_bucket: Option<String>,
    person_id: Option<Uuid>,
    bbox: Option<String>,
    is_favorite: Option<bool>,
    is_trashed: Option<bool>,
    visibility: Option<String>,
    album_id: Option<Uuid>,
    user_id: Option<Uuid>,
}

impl Mock {
    fn matching(&self, q: &BucketQuery) -> Vec<Asset> {
        let area: Option<Vec<f64>> =
            q.bbox.as_ref().map(|b| b.split(',').map(|v| v.parse().expect("bbox")).collect());
        let people = self.people.lock().unwrap();
        let album: Option<Vec<Uuid>> = q.album_id.map(|id| {
            self.albums
                .lock()
                .unwrap()
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.assets.clone())
                .unwrap_or_default()
        });
        let unlocked = self.pin.lock().unwrap().1;
        let keep = |a: &&Asset| {
            a.trashed == q.is_trashed.unwrap_or(false)
                && q.visibility.as_ref().map_or(a.visibility != "locked" || a.trashed, |v| a.visibility == v)
                && (a.visibility != "locked" || unlocked)
                && q.is_favorite.is_none_or(|f| a.favorite == f)
                && q.user_id.is_none_or(|id| id == uuid(2) && a.n % 9 == 0)
                && album.as_ref().is_none_or(|l| l.contains(&a.id()))
                && q.time_bucket.as_ref().is_none_or(|t| t.starts_with(&a.month))
                && q.person_id.is_none_or(|id| people.of(a.n) == Some(id))
                && area.as_ref().is_none_or(|b| {
                    place(a.n).is_some_and(|p| (b[0]..=b[2]).contains(&p.3) && (b[1]..=b[3]).contains(&p.2))
                })
        };
        self.assets.lock().unwrap().iter().filter(keep).cloned().collect()
    }
}

async fn buckets(State(mock): Shared, Query(q): Query<BucketQuery>) -> Json<Value> {
    let mut out: Vec<(String, u32)> = Vec::new();
    for a in mock.matching(&q) {
        match out.last_mut() {
            Some((month, n)) if *month == a.month => *n += 1,
            _ => out.push((a.month, 1)),
        }
    }
    Json(out.into_iter().map(|(m, n)| json!({ "timeBucket": format!("{m}-01"), "count": n })).collect())
}

async fn people(State(mock): Shared) -> Json<Value> {
    let people = mock.people.lock().unwrap();
    let list: Vec<Value> = people.list.iter().map(|p| people.json(p.id)).collect();
    Json(json!({ "total": list.len(), "hidden": 1, "hasNextPage": false, "people": list }))
}

async fn create_person(State(mock): Shared, Json(body): Json<Value>) -> Response {
    let mut people = mock.people.lock().unwrap();
    let id = uuid(21_000_000 + people.list.len() as u32);
    let name = body["name"].as_str().map(str::to_owned);
    people.list.push(Person { id, name, birth_date: None, hidden: false, version: 0 });
    (StatusCode::CREATED, Json(people.json(id))).into_response()
}

async fn update_person(State(mock): Shared, Path(id): Path<Uuid>, Json(body): Json<Value>) -> Response {
    let mut people = mock.people.lock().unwrap();
    let Some(p) = people.list.iter_mut().find(|p| p.id == id) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if let Some(name) = body.get("name") {
        p.name = name.as_str().map(str::to_owned);
    }
    if let Some(date) = body.get("birthDate") {
        p.birth_date = date.as_str().map(str::to_owned);
    }
    if let Some(hidden) = body["isHidden"].as_bool() {
        p.hidden = hidden;
    }
    p.version += 1;
    Json(people.json(id)).into_response()
}

async fn merge_people(State(mock): Shared, Json(body): Json<Value>) -> Json<Value> {
    let ids: Vec<Uuid> = serde_json::from_value(body["ids"].clone()).expect("ids");
    let mut people = mock.people.lock().unwrap();
    for other in &ids[1..] {
        people.list.retain(|p| p.id != *other);
        people.merged.insert(*other, ids[0]);
    }
    Json(ids.iter().map(|id| json!({ "id": id, "success": true })).collect())
}

/// Alles für Seitenleiste, Alben, Papierkorb, Suche und Hochladen.
fn web_routes() -> Router<Arc<Mock>> {
    let ok = || async { StatusCode::NO_CONTENT };
    Router::new()
        .route("/users/me/preferences", get(preferences).patch(preferences))
        .route("/users/{id}/profile-image", get(avatar))
        .route("/users/profile-image", post(ok))
        .route("/server/ping", get(|| async { Json(json!({ "res": "pong" })) }))
        .route("/server/about", get(|| async { Json(json!({ "version": "v4.0.1" })) }))
        .route("/server/config", get(|| async { Json(json!({ "trashDays": 30, "userDeleteDelay": 7 })) }))
        .route("/server/storage", get(storage))
        .route("/server/media-types", get(media_types))
        .route("/server/statistics", get(statistics))
        .route("/queues", get(queues))
        .route("/queues/{name}", put(ok))
        .route("/notifications", get(notifications).put(ok))
        .route("/sessions", get(sessions))
        .route(
            "/assets/statistics",
            get(|| async { Json(json!({ "images": 900, "videos": 100, "total": 1000 })) }),
        )
        .route("/albums", get(albums).post(create_album))
        .route("/albums/{id}", get(album).patch(update_album).delete(delete_album))
        .route("/albums/{id}/assets", put(album_add).delete(album_remove))
        .route("/assets", patch(edit_assets).delete(delete_assets).post(upload))
        .route("/assets/bulk-upload-check", post(upload_check))
        .route("/assets/{id}/original", get(original))
        .route("/download/archive", post(|| async { b"PK-Testarchiv".to_vec() }))
        .route("/trash/restore/assets", post(restore_assets))
        .route("/trash/restore", post(restore_all))
        .route("/trash/empty", post(empty_trash))
        .route("/auth/status", get(lock_status))
        .route("/auth/pin-code", post(create_pin).put(ok).delete(ok))
        .route("/auth/session/unlock", post(unlock))
        .route("/auth/session/lock", post(lock))
        .route("/search/explore", get(explore))
        .route("/search/smart", post(search))
        .route("/search/metadata", post(search))
        .route("/search/large-assets", post(large))
}

async fn avatar() -> Response {
    portrait(13)
}

async fn storage(State(mock): Shared) -> Json<Value> {
    let extra: usize = mock.uploads.lock().unwrap().iter().map(|u| u.2).sum();
    Json(json!({ "diskSizeRaw": 965_617_971_200_u64, "diskUseRaw": 286_796_440_371_u64 + extra as u64 }))
}

async fn media_types() -> Json<Value> {
    Json(
        json!({ "image": [".jpg", ".jpeg", ".heic", ".png"], "video": [".mov", ".mp4"], "sidecar": [".xmp"] }),
    )
}

async fn statistics() -> Json<Value> {
    Json(json!({ "photos": 90_000, "videos": 10_000, "usage": 286_000_000_000_u64, "usageByUser": [
        { "userName": "Test Person", "photos": 80_000, "videos": 9_000, "usage": 250_000_000_000_u64,
          "quotaSizeInBytes": null },
        { "userName": "Robin", "photos": 10_000, "videos": 1_000, "usage": 36_000_000_000_u64,
          "quotaSizeInBytes": 100_000_000_000_u64 } ] }))
}

async fn queues() -> Json<Value> {
    let queue = |(name, active, waiting, failed): (&str, u32, u32, u32)| {
        json!({ "name": name, "isPaused": false, "statistics": { "active": active, "waiting": waiting,
            "failed": failed, "delayed": 0, "paused": 0, "completed": 5 } })
    };
    let list = [("thumbnailGeneration", 2, 140, 0), ("smartSearch", 0, 0, 3), ("ocr", 0, 0, 0)];
    Json(list.into_iter().map(queue).collect())
}

async fn notifications() -> Json<Value> {
    Json(
        json!([{ "id": uuid(7), "title": "Album geteilt", "description": "Robin hat ein Album mit dir geteilt",
        "createdAt": "2026-12-28T10:00:00.000Z", "level": "info", "type": "Custom" }]),
    )
}

async fn sessions() -> Json<Value> {
    Json(json!([
        { "id": uuid(8), "updatedAt": "2026-12-28T10:00:00.000Z", "current": true, "deviceOS": "macOS",
          "deviceType": "Fotofenster" },
        { "id": uuid(9), "updatedAt": "2026-12-20T10:00:00.000Z", "current": false, "deviceOS": "iOS",
          "deviceType": "iPhone" } ]))
}

async fn albums(State(mock): Shared) -> Json<Value> {
    Json(mock.albums.lock().unwrap().iter().map(Album::json).collect())
}

fn ids(body: &Value) -> Vec<Uuid> {
    serde_json::from_value(body.clone()).expect("ids")
}

async fn create_album(State(mock): Shared, Json(body): Json<Value>) -> Response {
    let mut albums = mock.albums.lock().unwrap();
    let assets = ids(&body["assetIds"]);
    let name = body["albumName"].as_str().expect("Name").to_owned();
    let id = uuid(41_000_000 + albums.len() as u32);
    albums.push(Album { id, name, cover: assets.first().copied(), assets, shared: false });
    (StatusCode::CREATED, Json(albums.last().unwrap().json())).into_response()
}

async fn update_album(State(mock): Shared, Path(id): Path<Uuid>, Json(body): Json<Value>) -> Response {
    let mut albums = mock.albums.lock().unwrap();
    let Some(album) = albums.iter_mut().find(|a| a.id == id) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if let Some(name) = body["albumName"].as_str() {
        album.name = name.to_owned();
    }
    if let Some(cover) = body["albumThumbnailAssetId"].as_str() {
        album.cover = cover.parse().ok();
    }
    Json(album.json()).into_response()
}

async fn album(State(mock): Shared, Path(id): Path<Uuid>) -> Response {
    let albums = mock.albums.lock().unwrap();
    albums
        .iter()
        .find(|a| a.id == id)
        .map_or(StatusCode::BAD_REQUEST.into_response(), |a| Json(a.json()).into_response())
}

async fn preferences() -> Json<Value> {
    let mut all = check::sample("UserPreferencesResponseDto");
    for key in ["people", "tags", "folders", "memories", "sharedLinks", "ratings", "recentlyAdded"] {
        if key != "recentlyAdded" {
            all[key]["enabled"] = json!(true);
        }
        all[key]["sidebarWeb"] = json!(!matches!(key, "ratings"));
    }
    all["ratings"].as_object_mut().unwrap().remove("sidebarWeb");
    Json(all)
}

async fn delete_album(State(mock): Shared, Path(id): Path<Uuid>) -> StatusCode {
    mock.albums.lock().unwrap().retain(|a| a.id != id);
    StatusCode::NO_CONTENT
}

async fn album_add(State(mock): Shared, Path(id): Path<Uuid>, Json(body): Json<Value>) -> Json<Value> {
    for album in mock.albums.lock().unwrap().iter_mut().filter(|a| a.id == id) {
        album.assets.extend(ids(&body["ids"]));
    }
    Json(json!([]))
}

async fn album_remove(State(mock): Shared, Path(id): Path<Uuid>, Json(body): Json<Value>) -> Json<Value> {
    let gone = ids(&body["ids"]);
    for album in mock.albums.lock().unwrap().iter_mut().filter(|a| a.id == id) {
        album.assets.retain(|a| !gone.contains(a));
    }
    Json(json!([]))
}

impl Mock {
    fn change(&self, body: &Value, change: impl Fn(&mut Asset)) {
        let ids = ids(&body["ids"]);
        self.assets.lock().unwrap().iter_mut().filter(|a| ids.contains(&a.id())).for_each(change);
    }
}

async fn edit_assets(State(mock): Shared, Json(body): Json<Value>) -> StatusCode {
    mock.change(&body, |a| {
        if let Some(favorite) = body["isFavorite"].as_bool() {
            a.favorite = favorite;
        }
        match body["visibility"].as_str() {
            Some("timeline") => a.visibility = "timeline",
            Some("archive") => a.visibility = "archive",
            Some("locked") => a.visibility = "locked",
            _ => {}
        }
    });
    StatusCode::NO_CONTENT
}

async fn delete_assets(State(mock): Shared, Json(body): Json<Value>) -> StatusCode {
    if body["force"] == true {
        let gone = ids(&body["ids"]);
        mock.assets.lock().unwrap().retain(|a| !gone.contains(&a.id()));
    } else {
        mock.change(&body, |a| a.trashed = true);
    }
    StatusCode::NO_CONTENT
}

async fn restore_assets(State(mock): Shared, Json(body): Json<Value>) -> Json<Value> {
    mock.change(&body, |a| a.trashed = false);
    Json(json!({ "count": 1 }))
}

async fn restore_all(State(mock): Shared) -> Json<Value> {
    mock.assets.lock().unwrap().iter_mut().for_each(|a| a.trashed = false);
    Json(json!({ "count": 1 }))
}

async fn empty_trash(State(mock): Shared) -> Json<Value> {
    mock.assets.lock().unwrap().retain(|a| !a.trashed);
    Json(json!({ "count": 1 }))
}

async fn lock_status(State(mock): Shared) -> Json<Value> {
    let pin = mock.pin.lock().unwrap();
    Json(json!({ "pinCode": pin.0.is_some(), "password": true, "isElevated": pin.1 }))
}

async fn create_pin(State(mock): Shared, Json(body): Json<Value>) -> StatusCode {
    mock.pin.lock().unwrap().0 = body["pinCode"].as_str().map(str::to_owned);
    StatusCode::NO_CONTENT
}

async fn unlock(State(mock): Shared, Json(body): Json<Value>) -> Response {
    let mut pin = mock.pin.lock().unwrap();
    if pin.0.as_deref() != body["pinCode"].as_str() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "message": "Wrong PIN code" }))).into_response();
    }
    pin.1 = true;
    StatusCode::NO_CONTENT.into_response()
}

async fn lock(State(mock): Shared) -> StatusCode {
    mock.pin.lock().unwrap().1 = false;
    StatusCode::NO_CONTENT
}

impl Mock {
    fn asset_json(&self, n: u32) -> Value {
        let p = self.picture(n);
        let (width, height) = ((1000.0 * p.ratio) as u32, 1000);
        json!({ "id": uuid(n), "originalFileName": format!("IMG_{n:05}.HEIC"), "originalPath": "/test",
            "ownerId": uuid(1), "localDateTime": "2026-12-01T12:00:00.000Z", "width": width, "height": height, "type": "IMAGE",
            "thumbhash": p.hash, "duration": null, "livePhotoVideoId": null, "isFavorite": false })
    }
}

async fn explore(State(mock): Shared) -> Json<Value> {
    let item = |value: &str, n: u32| json!({ "value": value, "data": mock.asset_json(n) });
    let cities: Vec<Value> = (0..).zip(CITIES).map(|(i, c)| item(c.0, i * 3)).collect();
    let recent: Vec<Value> = (0..12).map(|n| item("2026-12-01T12:00:00.000Z", n)).collect();
    Json(
        json!([{ "fieldName": "exifInfo.city", "items": cities }, { "fieldName": "createdAt", "items": recent }]),
    )
}

/// Drei Seiten mit je hundert Treffern.
async fn search(State(mock): Shared, Json(body): Json<Value>) -> Json<Value> {
    let page = body["page"].as_u64().unwrap_or(1) as u32;
    let count = mock.numbers.len() as u32;
    let items: Vec<Value> = ((page - 1) * 100..page * 100).map(|i| mock.asset_json(i * 37 % count)).collect();
    let next = (page < 3).then(|| (page + 1).to_string());
    Json(json!({ "assets": { "count": items.len(), "items": items, "nextPage": next, "nextCursor": null } }))
}

async fn large(State(mock): Shared) -> Json<Value> {
    Json((0..40).map(|n| mock.asset_json(n * 5)).collect())
}

async fn original(State(mock): Shared, Path(id): Path<Uuid>) -> Response {
    let Some(&n) = mock.numbers.get(&id) else { return StatusCode::NOT_FOUND.into_response() };
    mock.picture(n).preview.clone().into_response()
}

async fn upload_check(State(mock): Shared, Json(body): Json<Value>) -> Json<Value> {
    let sum = body["assets"][0]["checksum"].as_str().expect("Prüfsumme");
    let known = mock.uploads.lock().unwrap().iter().any(|u| u.1 == sum);
    let result = if known {
        json!({ "id": "1", "action": "reject", "reason": "duplicate", "assetId": uuid(0) })
    } else {
        json!({ "id": "1", "action": "accept" })
    };
    Json(json!({ "results": [result] }))
}

async fn upload(State(mock): Shared, headers: HeaderMap, mut form: axum::extract::Multipart) -> Response {
    let sum = headers["x-immich-checksum"].to_str().expect("Prüfsumme").to_owned();
    let (mut name, mut size, mut fields) = (String::new(), 0, Vec::new());
    while let Some(field) = form.next_field().await.expect("Formular") {
        fields.push(field.name().unwrap_or_default().to_owned());
        if field.name() == Some("assetData") {
            name = field.file_name().unwrap_or_default().to_owned();
            size = field.bytes().await.expect("Datei").len();
        }
    }
    if !["fileCreatedAt", "fileModifiedAt", "assetData"].iter().all(|f| fields.iter().any(|g| g == f)) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    mock.uploads.lock().unwrap().push((name, sum, size));
    (StatusCode::CREATED, Json(json!({ "id": uuid(0), "status": "created" }))).into_response()
}

#[derive(serde::Deserialize)]
struct IdQuery {
    id: Uuid,
}

async fn faces(State(mock): Shared, Query(q): Query<IdQuery>) -> Response {
    let Some(&n) = mock.numbers.get(&q.id) else { return StatusCode::NOT_FOUND.into_response() };
    let people = mock.people.lock().unwrap();
    let person = people.of(n).map_or(Value::Null, |id| people.json(id));
    Json(json!([{ "id": uuid(FACE + n), "imageWidth": 1000, "imageHeight": 1000, "boundingBoxX1": 400,
        "boundingBoxX2": 600, "boundingBoxY1": 300, "boundingBoxY2": 550, "person": person }]))
    .into_response()
}

async fn assign_face(State(mock): Shared, Path(person): Path<Uuid>, Json(body): Json<Value>) -> Response {
    let face: Uuid = serde_json::from_value(body["id"].clone()).expect("id");
    let Some(n) = mock.numbers.values().find(|n| uuid(FACE + **n) == face) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut people = mock.people.lock().unwrap();
    people.assigned.insert(*n, person);
    Json(people.json(person)).into_response()
}

async fn markers(State(mock): Shared) -> Json<Value> {
    let all = mock.assets.lock().unwrap();
    let marker = |a: &Asset| {
        let (city, country, lat, lon) = place(a.n)?;
        Some(json!({ "id": a.id(), "lat": lat, "lon": lon, "city": city, "state": null, "country": country }))
    };
    Json(all.iter().filter_map(marker).collect())
}

async fn bucket(State(mock): Shared, Query(q): Query<BucketQuery>) -> Json<Value> {
    mock.bucket_requests.fetch_add(1, Ordering::Relaxed);
    let list = mock.matching(&q);
    let col = |f: &dyn Fn(&Asset) -> Value| list.iter().map(f).collect::<Value>();
    Json(json!({
        "id": col(&|a| json!(a.id())),
        "ownerId": col(&|_| json!(uuid(1))),
        "ratio": col(&|a| json!(mock.picture(a.n).ratio)),
        "isFavorite": col(&|a| json!(a.favorite)),
        "visibility": col(&|_| json!("timeline")),
        "isTrashed": col(&|_| json!(false)),
        "isImage": col(&|a| json!(!mock.is_video(a.n))),
        "thumbhash": col(&|a| json!(mock.picture(a.n).hash)),
        "createdAt": col(&|a| json!(format!("{}-{:02}T10:00:00.000Z", a.month, a.day))),
        "fileCreatedAt": col(&|a| json!(format!("{}-{:02}T10:00:00.000Z", a.month, a.day))),
        "localOffsetHours": col(&|_| json!(2)),
        "duration": col(&|a| if mock.is_video(a.n) { json!(5_000) } else { Value::Null }),
        "stack": col(&|a| if a.n % 23 == 1 { json!([uuid(a.n + 80_000_000), "3"]) } else { Value::Null }),
        "projectionType": col(&|_| Value::Null),
        "livePhotoVideoId": col(&|a| json!(mock.live(a.n))),
    }))
}

async fn asset(State(mock): Shared, Path(id): Path<Uuid>) -> Response {
    let Some(&n) = mock.numbers.get(&id) else { return StatusCode::NOT_FOUND.into_response() };
    Json(json!({
        "id": id, "originalFileName": format!("IMG_{n:05}.HEIC"), "originalMimeType": "image/heic",
        "originalPath": "/test", "localDateTime": "2026-01-01T12:00:00.000Z", "width": 4032, "height": 3024,
        "exifInfo": { "make": "Apple", "model": "iPhone 17 Pro", "lensModel": "Hauptkamera 24 mm",
            "exifImageWidth": (3000.0 * mock.picture(n).ratio) as u32, "exifImageHeight": 3000, "orientation": "1",
            "fNumber": 1.78, "focalLength": 6.86, "iso": 80, "exposureTime": "1/250", "fileSizeInByte": 2_480_000,
            "latitude": 52.5163, "longitude": 13.3777, "city": "Berlin", "state": "Berlin",
            "country": "Deutschland", "description": "Ein erfundenes Testfoto" },
        "people": [], "ownerId": uuid(1), "visibility": "timeline", "isEdited": false,
        "type": "IMAGE", "thumbhash": mock.picture(n).hash,
        "tags": [{ "id": uuid(70_000_001), "name": "Italien", "value": "Reise/Italien", "createdAt": "x", "updatedAt": "x" }],
        "stack": (n % 23 == 1).then(|| json!({ "id": uuid(n + 80_000_000), "primaryAssetId": id, "assetCount": 3 })),
    }))
    .into_response()
}

async fn thumbnail(
    State(mock): Shared,
    Path(id): Path<Uuid>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(&n) = mock.numbers.get(&id) else { return StatusCode::NOT_FOUND.into_response() };
    let p = mock.picture(n);
    match q.get("size").map(String::as_str) {
        Some("preview" | "fullsize") => {
            ([(header::CONTENT_TYPE, "image/jpeg")], p.preview.clone()).into_response()
        }
        _ => ([(header::CONTENT_TYPE, "image/webp")], p.thumb.clone()).into_response(),
    }
}

async fn face(Path(id): Path<Uuid>) -> Response {
    portrait((0..12).find(|i| uuid(20_000_000 + i) == id).unwrap_or(3) as usize)
}

/// Mit Teilabrufen (Range), weil AVPlayer sie verlangt.
async fn video(State(mock): Shared, headers: HeaderMap) -> Response {
    let Some(data) = mock.video.as_ref().and_then(|p| std::fs::read(p).ok()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let kind = (header::CONTENT_TYPE, "video/mp4".to_owned());
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|v| {
        let (from, to) = v.strip_prefix("bytes=")?.split_once('-')?;
        let to = to.parse().unwrap_or(data.len() - 1).min(data.len() - 1);
        Some((from.parse::<usize>().ok()?, to))
    });
    match range {
        Some((from, to)) if from <= to => {
            let info = format!("bytes {from}-{to}/{}", data.len());
            let headers = [kind, (header::CONTENT_RANGE, info), (header::ACCEPT_RANGES, "bytes".to_owned())];
            (StatusCode::PARTIAL_CONTENT, headers, data[from..=to].to_vec()).into_response()
        }
        _ => ([kind, (header::ACCEPT_RANGES, "bytes".to_owned())], data).into_response(),
    }
}

async fn sync_stream(State(mock): Shared) -> String {
    let changes = mock.changes.lock().unwrap();
    if changes.reset {
        return "{\"type\":\"SyncResetV1\",\"ack\":\"SyncResetV1|reset\",\"data\":{}}\n".into();
    }
    let mut out: String = changes.pending.iter().map(|v| format!("{v}\n")).collect();
    out += "{\"type\":\"SyncCompleteV1\",\"ack\":\"SyncCompleteV1|1\",\"data\":{}}\n";
    out
}

async fn sync_ack(State(mock): Shared, Json(body): Json<Value>) -> StatusCode {
    let mut changes = mock.changes.lock().unwrap();
    for ack in body["acks"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if ack.starts_with("SyncResetV1") {
            changes.reset = false;
        }
        if ack.starts_with("AssetV2") {
            changes.pending.clear();
        }
        changes.acked.push(ack.to_owned());
    }
    StatusCode::NO_CONTENT
}
