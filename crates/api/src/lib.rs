//! Client für die Immich-API (v4.0.1).

pub mod types;

use std::path::Path;
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use reqwest::Body;
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::multipart::{Form, Part};
use reqwest::{Method, RequestBuilder, Response, StatusCode, Url, redirect};
use serde::de::DeserializeOwned;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use types::*;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Die Server-Adresse ist ungültig.")]
    BadUrl,
    #[error("Anmeldung abgelehnt oder abgelaufen.")]
    Unauthorized,
    #[error("Der Server meldet Fehler {status}: {message}")]
    Server { status: u16, message: String },
    #[error("Keine Verbindung zum Server.")]
    Network(#[source] reqwest::Error),
    #[error("Unerwartete Antwort vom Server.")]
    Decode(#[source] serde_json::Error),
    #[error("Datei: {0}")]
    File(#[source] std::io::Error),
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Self::Network(e.without_url())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Zugangsdaten. `Debug` zeigt absichtlich nie das Geheimnis.
#[derive(Clone, PartialEq, Eq)]
pub enum Auth {
    Session(String),
    ApiKey(String),
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Session(_) => "Session(***)",
            Self::ApiKey(_) => "ApiKey(***)",
        })
    }
}

impl Auth {
    /// Kopfzeile für Anfragen, auch für den Video-Player.
    pub fn header(&self) -> (&'static str, &str) {
        match self {
            Self::Session(t) => ("x-immich-user-token", t),
            Self::ApiKey(k) => ("x-api-key", k),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThumbSize {
    Thumbnail,
    Preview,
    Fullsize,
}

impl ThumbSize {
    fn as_str(self) -> &'static str {
        match self {
            Self::Thumbnail => "thumbnail",
            Self::Preview => "preview",
            Self::Fullsize => "fullsize",
        }
    }
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: Url,
    auth: Option<Auth>,
}

/// Macht aus einer Eingabe wie `foto.example.de` die Adresse `https://foto.example.de/api/`.
pub fn normalize_url(input: &str) -> Result<Url> {
    let s = input.trim().trim_end_matches('/');
    let s = s.strip_suffix("/api").unwrap_or(s);
    if s.is_empty() {
        return Err(Error::BadUrl);
    }
    let full = if s.contains("://") { format!("{s}/api/") } else { format!("https://{s}/api/") };
    let url = Url::parse(&full).map_err(|_| Error::BadUrl)?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(Error::BadUrl);
    }
    Ok(url)
}

/// Hängt Angaben richtig kodiert an einen Pfad an: `view/folder` → `view/folder?path=%2Ffotos`.
pub fn with_query(path: &str, query: &[(&str, &str)]) -> String {
    let query: Vec<String> = query.iter().map(|(k, v)| format!("{k}={}", segment(v))).collect();
    format!("{path}?{}", query.join("&"))
}

/// Kodiert einen Namen, damit er als Teil eines Pfades nichts anderes bedeuten kann.
pub fn segment(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'~') || b == b'.' && text.len() > 2 {
            out.push(char::from(b));
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// Weiterleitungen nur innerhalb desselben Servers folgen, damit der Zugangsschlüssel
/// nie an fremde Adressen geht.
fn same_origin_redirects() -> redirect::Policy {
    redirect::Policy::custom(|attempt| {
        let same = attempt.previous().first().is_some_and(|first| first.origin() == attempt.url().origin());
        if same && attempt.previous().len() < 5 { attempt.follow() } else { attempt.stop() }
    })
}

impl Client {
    pub fn new(server: &str, auth: Option<Auth>) -> Result<Self> {
        let base = normalize_url(server)?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("Fotofenster/", env!("CARGO_PKG_VERSION"), " (macOS)"))
            .redirect(same_origin_redirects())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .http2_adaptive_window(true)
            .pool_idle_timeout(Duration::from_secs(300))
            .build()?;
        Ok(Self { http, base, auth })
    }

    /// Gleiche Verbindung, andere Zugangsdaten.
    pub fn with_auth(&self, auth: Auth) -> Self {
        Self { auth: Some(auth), ..self.clone() }
    }

    pub fn auth(&self) -> Option<&Auth> {
        self.auth.as_ref()
    }

    fn url(&self, path: &str) -> Url {
        self.base.join(path).expect("feste Pfade sind gültig")
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let mut headers = HeaderMap::new();
        if let Some(auth) = &self.auth {
            let (name, value) = auth.header();
            if let Ok(mut v) = HeaderValue::from_str(value) {
                v.set_sensitive(true);
                headers.insert(name, v);
            }
        }
        self.http.request(method, self.url(path)).headers(headers)
    }

    async fn send(req: RequestBuilder) -> Result<Response> {
        let res = req.send().await?;
        let status = res.status();
        if status.is_success() {
            return Ok(res);
        }
        if status == StatusCode::UNAUTHORIZED {
            return Err(Error::Unauthorized);
        }
        let body = res.bytes().await.unwrap_or_default();
        let message = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| status.canonical_reason().unwrap_or("unbekannt").to_owned());
        Err(Error::Server { status: status.as_u16(), message })
    }

    async fn json<T: DeserializeOwned>(req: RequestBuilder) -> Result<T> {
        let body = Self::send(req).await?.bytes().await?;
        serde_json::from_slice(&body).map_err(Error::Decode)
    }

    /// Allgemeiner Aufruf für Seiten, die direkt mit den JSON-Daten des Servers arbeiten.
    /// Leere Antworten und reiner Text werden zu `null`.
    pub async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value> {
        let method = Method::from_bytes(method.as_bytes()).map_err(|_| Error::BadUrl)?;
        let mut req = self.request(method, path);
        if let Some(body) = body {
            req = req.json(body);
        }
        let body = Self::send(req).await?.bytes().await?;
        Ok(serde_json::from_slice(&body).unwrap_or_default())
    }

    /// Speichert eine Antwort (z. B. eine Datenbank-Sicherung) als Datei.
    pub async fn save(&self, path: &str, to: &Path) -> Result<()> {
        self.write(self.request(Method::GET, path), to).await
    }

    pub async fn login(&self, email: &str, password: &str) -> Result<LoginResponse> {
        let req = self.request(Method::POST, "auth/login");
        Self::json(req.json(&json!({ "email": email, "password": password }))).await
    }

    pub async fn logout(&self) -> Result<()> {
        Self::send(self.request(Method::POST, "auth/logout")).await.map(drop)
    }

    pub async fn me(&self) -> Result<User> {
        Self::json(self.request(Method::GET, "users/me")).await
    }

    /// Dieselben Filter wie die Weboberfläche.
    fn timeline(&self, path: &str, scope: Scope) -> RequestBuilder {
        let req = self.request(Method::GET, path);
        let shown = ("visibility", "timeline");
        let stacked = ("withStacked", "true");
        match scope {
            Scope::All | Scope::List => req.query(&[shown, stacked, ("withPartners", "true")]),
            Scope::Person(id) => req.query(&[shown, ("personId", &id.to_string())]),
            Scope::Area([w, s, e, n]) => {
                let area = format!("{w:.6},{s:.6},{e:.6},{n:.6}");
                req.query(&[shown, ("withPartners", "true"), ("bbox", &area)])
            }
            Scope::Recent => req.query(&[shown, ("orderBy", "createdAt")]),
            Scope::Favorites => req.query(&[("isFavorite", "true"), stacked]),
            Scope::Archive => req.query(&[("visibility", "archive"), stacked]),
            Scope::Trash => req.query(&[("isTrashed", "true")]),
            Scope::Locked => req.query(&[("visibility", "locked")]),
            Scope::Album(id) => req.query(&[("albumId", &*id.to_string()), ("order", "desc")]),
            Scope::Tag(id) => req.query(&[shown, stacked, ("tagId", &id.to_string())]),
            Scope::Partner(id) => req.query(&[shown, stacked, ("userId", &id.to_string())]),
        }
    }

    pub async fn time_buckets(&self, scope: Scope) -> Result<Vec<TimeBucket>> {
        Self::json(self.timeline("timeline/buckets", scope)).await
    }

    pub async fn time_bucket(&self, scope: Scope, bucket: &str) -> Result<TimeBucketAssets> {
        Self::json(self.timeline("timeline/bucket", scope).query(&[("timeBucket", bucket)])).await
    }

    /// Alle Personen, auch ausgeblendete; benannte zuerst (Reihenfolge des Servers).
    pub async fn people(&self) -> Result<Vec<Person>> {
        let mut all = Vec::new();
        for page in 1.. {
            let query = [("withHidden", "true"), ("size", "1000"), ("page", &page.to_string())];
            let res: People = Self::json(self.request(Method::GET, "people").query(&query)).await?;
            let done = !res.has_next_page || res.people.is_empty();
            all.extend(res.people);
            if done {
                break;
            }
        }
        Ok(all)
    }

    pub async fn update_person(&self, id: Uuid, change: &PersonChange) -> Result<Person> {
        let text = |v: &String| if v.is_empty() { serde_json::Value::Null } else { json!(v) };
        let mut body = serde_json::Map::new();
        if let Some(name) = &change.name {
            body.insert("name".into(), text(name));
        }
        if let Some(date) = &change.birth_date {
            body.insert("birthDate".into(), text(date));
        }
        if let Some(hidden) = change.hidden {
            body.insert("isHidden".into(), json!(hidden));
        }
        Self::json(self.request(Method::PATCH, &format!("people/{id}")).json(&body)).await
    }

    pub async fn create_person(&self, name: &str) -> Result<Person> {
        Self::json(self.request(Method::POST, "people").json(&json!({ "name": name }))).await
    }

    /// Führt `others` mit `keep` zusammen. `keep` bleibt bestehen.
    pub async fn merge_people(&self, keep: Uuid, others: &[Uuid]) -> Result<()> {
        let ids: Vec<Uuid> = std::iter::once(keep).chain(others.iter().copied()).collect();
        let req = self.request(Method::POST, "people/merge").json(&json!({ "ids": ids }));
        let results: Vec<BulkResult> = Self::json(req).await?;
        if results.iter().all(|r| r.success) {
            return Ok(());
        }
        Err(Error::Server { status: 200, message: "Zusammenführen wurde abgelehnt".into() })
    }

    pub async fn faces(&self, asset: Uuid) -> Result<Vec<Face>> {
        Self::json(self.request(Method::GET, "faces").query(&[("id", asset)])).await
    }

    /// Ordnet ein einzelnes Gesicht einer Person zu.
    pub async fn assign_face(&self, face: Uuid, person: Uuid) -> Result<()> {
        let req = self.request(Method::PUT, &format!("faces/{person}")).json(&json!({ "id": face }));
        Self::send(req).await.map(drop)
    }

    pub async fn map_markers(&self) -> Result<Vec<Marker>> {
        Self::json(self.request(Method::GET, "map/markers").query(&[("withPartners", "true")])).await
    }

    pub async fn asset(&self, id: Uuid) -> Result<Asset> {
        Self::json(self.request(Method::GET, &format!("assets/{id}"))).await
    }

    pub async fn thumbnail(&self, id: Uuid, size: ThumbSize) -> Result<Bytes> {
        let req = self
            .request(Method::GET, &format!("assets/{id}/thumbnail"))
            .query(&[("size", size.as_str()), ("edited", "true")]);
        Ok(Self::send(req).await?.bytes().await?)
    }

    /// Vorschau ohne die Änderungen aus dem Bild-Editor.
    pub async fn unedited(&self, id: Uuid) -> Result<Bytes> {
        let req = self
            .request(Method::GET, &format!("assets/{id}/thumbnail"))
            .query(&[("size", "preview"), ("edited", "false")]);
        Ok(Self::send(req).await?.bytes().await?)
    }

    pub async fn person_thumbnail(&self, id: Uuid) -> Result<Bytes> {
        let req = self.request(Method::GET, &format!("people/{id}/thumbnail"));
        Ok(Self::send(req).await?.bytes().await?)
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        Self::json(self.request(Method::GET, path)).await
    }

    pub async fn preferences(&self) -> Result<Preferences> {
        self.get("users/me/preferences").await
    }

    pub async fn rename_me(&self, name: &str) -> Result<User> {
        Self::json(self.request(Method::PATCH, "users/me").json(&json!({ "name": name }))).await
    }

    pub async fn profile_image(&self, user: Uuid) -> Result<Bytes> {
        let req = self.request(Method::GET, &format!("users/{user}/profile-image"));
        Ok(Self::send(req).await?.bytes().await?)
    }

    pub async fn set_profile_image(&self, name: String, data: Vec<u8>) -> Result<()> {
        let form = Form::new().part("file", Part::bytes(data).file_name(name));
        Self::send(self.request(Method::POST, "users/profile-image").multipart(form)).await.map(drop)
    }

    pub async fn storage(&self) -> Result<Storage> {
        self.get("server/storage").await
    }

    pub async fn about(&self) -> Result<About> {
        self.get("server/about").await
    }

    pub async fn server_config(&self) -> Result<ServerConfig> {
        self.get("server/config").await
    }

    /// Antwortet der Server?
    pub async fn ping(&self) -> Result<()> {
        let req = self.request(Method::GET, "server/ping").timeout(Duration::from_secs(8));
        Self::send(req).await.map(drop)
    }

    /// Ist die eingebaute Sicherung des Servers eingerichtet? Nur für Administratoren.
    pub async fn backup_configured(&self) -> Result<bool> {
        let status: serde_json::Value = self.get("futo-backups/integrations/immich/status").await?;
        Ok(status["repository"].is_object())
    }

    pub async fn albums(&self) -> Result<Vec<Album>> {
        self.get("albums").await
    }

    pub async fn create_album(&self, name: &str, assets: &[Uuid]) -> Result<Album> {
        let body = json!({ "albumName": name, "assetIds": assets });
        Self::json(self.request(Method::POST, "albums").json(&body)).await
    }

    pub async fn rename_album(&self, id: Uuid, name: &str) -> Result<()> {
        let body = json!({ "albumName": name });
        Self::send(self.request(Method::PATCH, &format!("albums/{id}")).json(&body)).await.map(drop)
    }

    pub async fn set_album_cover(&self, id: Uuid, asset: Uuid) -> Result<()> {
        let body = json!({ "albumThumbnailAssetId": asset });
        Self::send(self.request(Method::PATCH, &format!("albums/{id}")).json(&body)).await.map(drop)
    }

    /// Löscht nur das Album, nie die Fotos darin.
    pub async fn delete_album(&self, id: Uuid) -> Result<()> {
        Self::send(self.request(Method::DELETE, &format!("albums/{id}"))).await.map(drop)
    }

    pub async fn add_to_album(&self, id: Uuid, assets: &[Uuid]) -> Result<()> {
        let req = self.request(Method::PUT, &format!("albums/{id}/assets"));
        Self::send(req.json(&json!({ "ids": assets }))).await.map(drop)
    }

    pub async fn remove_from_album(&self, id: Uuid, assets: &[Uuid]) -> Result<()> {
        let req = self.request(Method::DELETE, &format!("albums/{id}/assets"));
        Self::send(req.json(&json!({ "ids": assets }))).await.map(drop)
    }

    /// Partner, die ihre Fotos mit mir teilen.
    pub async fn partners(&self) -> Result<Vec<User>> {
        Self::json(self.request(Method::GET, "partners").query(&[("direction", "shared-with")])).await
    }

    pub async fn set_favorite(&self, assets: &[Uuid], on: bool) -> Result<()> {
        let body = json!({ "ids": assets, "isFavorite": on });
        Self::send(self.request(Method::PATCH, "assets").json(&body)).await.map(drop)
    }

    /// `timeline`, `archive` oder `locked`
    pub async fn set_visibility(&self, assets: &[Uuid], visibility: &str) -> Result<()> {
        let body = json!({ "ids": assets, "visibility": visibility });
        Self::send(self.request(Method::PATCH, "assets").json(&body)).await.map(drop)
    }

    /// In den Papierkorb oder mit `forever` endgültig löschen.
    pub async fn delete_assets(&self, assets: &[Uuid], forever: bool) -> Result<()> {
        let body = json!({ "ids": assets, "force": forever });
        Self::send(self.request(Method::DELETE, "assets").json(&body)).await.map(drop)
    }

    pub async fn restore_assets(&self, assets: &[Uuid]) -> Result<()> {
        let req = self.request(Method::POST, "trash/restore/assets");
        Self::send(req.json(&json!({ "ids": assets }))).await.map(drop)
    }

    pub async fn restore_trash(&self) -> Result<()> {
        Self::send(self.request(Method::POST, "trash/restore")).await.map(drop)
    }

    pub async fn empty_trash(&self) -> Result<()> {
        Self::send(self.request(Method::POST, "trash/empty")).await.map(drop)
    }

    pub async fn lock_status(&self) -> Result<LockStatus> {
        self.get("auth/status").await
    }

    pub async fn create_pin(&self, pin: &str) -> Result<()> {
        Self::send(self.request(Method::POST, "auth/pin-code").json(&json!({ "pinCode": pin })))
            .await
            .map(drop)
    }

    pub async fn unlock(&self, pin: &str) -> Result<()> {
        let req = self.request(Method::POST, "auth/session/unlock");
        Self::send(req.json(&json!({ "pinCode": pin }))).await.map(drop)
    }

    pub async fn lock(&self) -> Result<()> {
        Self::send(self.request(Method::POST, "auth/session/lock")).await.map(drop)
    }

    pub async fn explore(&self) -> Result<Vec<ExploreField>> {
        self.get("search/explore").await
    }

    /// Eine Seite Suchergebnisse, gezählt ab 1.
    pub async fn search(&self, search: &Search, page: u32) -> Result<Found> {
        let (path, mut body) = match search {
            Search::Large => {
                let req = self.request(Method::POST, "search/large-assets").query(&[("size", "250")]);
                let items = Self::json(req).await?;
                return Ok(Found { items, next_page: None });
            }
            Search::Smart(text) => ("search/smart", json!({ "query": text, "language": "de" })),
            Search::FileName(text) => ("search/metadata", json!({ "originalFileName": text })),
            Search::Description(text) => ("search/metadata", json!({ "description": text })),
            Search::City(text) => ("search/metadata", json!({ "city": text })),
        };
        body["page"] = json!(page);
        body["size"] = json!(100);
        let result: SearchResult = Self::json(self.request(Method::POST, path).json(&body)).await?;
        Ok(result.assets)
    }

    pub async fn notifications(&self) -> Result<Vec<Notification>> {
        Self::json(self.request(Method::GET, "notifications").query(&[("unread", "true")])).await
    }

    pub async fn read_notifications(&self, ids: &[Uuid], now: &str) -> Result<()> {
        let body = json!({ "ids": ids, "readAt": now });
        Self::send(self.request(Method::PUT, "notifications").json(&body)).await.map(drop)
    }

    pub async fn sessions(&self) -> Result<Vec<Session>> {
        self.get("sessions").await
    }

    pub async fn end_session(&self, id: Uuid) -> Result<()> {
        Self::send(self.request(Method::DELETE, &format!("sessions/{id}"))).await.map(drop)
    }

    pub async fn my_counts(&self) -> Result<Counts> {
        self.get("assets/statistics").await
    }

    pub async fn server_stats(&self) -> Result<ServerStats> {
        self.get("server/statistics").await
    }

    pub async fn queues(&self) -> Result<Vec<Queue>> {
        self.get("queues").await
    }

    pub async fn pause_queue(&self, name: &str, paused: bool) -> Result<()> {
        let req = self.request(Method::PUT, &format!("queues/{name}"));
        Self::send(req.json(&json!({ "isPaused": paused }))).await.map(drop)
    }

    pub async fn media_types(&self) -> Result<MediaTypes> {
        self.get("server/media-types").await
    }

    /// Fragt mit der SHA-1-Prüfsumme (Base64), ob der Server die Datei schon hat.
    pub async fn check_upload(&self, checksum: &str) -> Result<UploadCheck> {
        let body = json!({ "assets": [{ "id": "1", "checksum": checksum }] });
        let req = self.request(Method::POST, "assets/bulk-upload-check").json(&body);
        let checks: UploadChecks = Self::json(req).await?;
        checks
            .results
            .into_iter()
            .next()
            .ok_or(Error::Server { status: 200, message: "leere Antwort".into() })
    }

    /// Lädt eine Datei hoch, ohne sie ganz in den Speicher zu holen. `sent` meldet jeden Block.
    pub async fn upload(
        &self,
        path: &Path,
        checksum: &str,
        modified: &str,
        sent: impl Fn(u64) + Send + Sync + 'static,
    ) -> Result<Uploaded> {
        let file = tokio::fs::File::open(path).await.map_err(Error::File)?;
        let size = file.metadata().await.map_err(Error::File)?.len();
        let stream = futures_util::stream::try_unfold((file, sent), |(mut file, sent)| async move {
            let mut buf = vec![0; 256 * 1024];
            let n = file.read(&mut buf).await?;
            buf.truncate(n);
            sent(n as u64);
            Ok::<_, std::io::Error>((n > 0).then(|| (Bytes::from(buf), (file, sent))))
        });
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let part = Part::stream_with_length(Body::wrap_stream(stream), size).file_name(name.clone());
        let form = Form::new()
            .text("fileCreatedAt", modified.to_owned())
            .text("fileModifiedAt", modified.to_owned())
            .text("isFavorite", "false")
            .text("filename", name)
            .part("assetData", part);
        let req = self.request(Method::POST, "assets").header("x-immich-checksum", checksum).multipart(form);
        Self::json(req).await
    }

    /// Original-Datei eines Fotos.
    pub async fn download_original(&self, id: Uuid, to: &Path) -> Result<()> {
        self.write(self.request(Method::GET, &format!("assets/{id}/original")), to).await
    }

    /// Mehrere Originale als ZIP.
    pub async fn download_zip(&self, ids: &[Uuid], to: &Path) -> Result<()> {
        let req = self.request(Method::POST, "download/archive").json(&json!({ "assetIds": ids }));
        self.write(req, to).await
    }

    async fn write(&self, req: RequestBuilder, to: &Path) -> Result<()> {
        let mut stream = Self::send(req).await?.bytes_stream();
        let mut file = tokio::fs::File::create_new(to).await.map_err(Error::File)?;
        while let Some(chunk) = stream.next().await {
            file.write_all(&chunk?).await.map_err(Error::File)?;
        }
        file.flush().await.map_err(Error::File)
    }

    pub fn video_url(&self, id: Uuid) -> String {
        self.url(&format!("assets/{id}/video/playback")).into()
    }

    /// Liest den Änderungs-Strom zeilenweise. Geht nur mit Sitzung, nicht mit API-Schlüssel.
    pub async fn sync_stream(&self, types: &[&str], mut on_line: impl FnMut(SyncLine)) -> Result<()> {
        let req = self.request(Method::POST, "sync/stream").json(&json!({ "types": types }));
        let mut stream = Self::send(req).await?.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            let mut start = 0;
            while let Some(n) = buf[start..].iter().position(|&b| b == b'\n') {
                parse_line(&buf[start..start + n], &mut on_line)?;
                start += n + 1;
            }
            buf.drain(..start);
        }
        parse_line(&buf, &mut on_line)
    }

    pub async fn sync_ack(&self, acks: &[String]) -> Result<()> {
        for chunk in acks.chunks(1000) {
            let req = self.request(Method::POST, "sync/ack").json(&json!({ "acks": chunk }));
            Self::send(req).await?;
        }
        Ok(())
    }
}

fn parse_line(line: &[u8], on_line: &mut impl FnMut(SyncLine)) -> Result<()> {
    if !line.trim_ascii().is_empty() {
        on_line(serde_json::from_slice(line).map_err(Error::Decode)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_normalized() {
        for input in ["foto.example.de", " https://foto.example.de/ ", "https://foto.example.de/api"] {
            assert_eq!(normalize_url(input).unwrap().as_str(), "https://foto.example.de/api/");
        }
        assert!(normalize_url("").is_err());
        assert!(normalize_url("ftp://foto.example.de").is_err());
    }

    #[test]
    fn auth_debug_hides_secret() {
        assert!(!format!("{:?}", Auth::ApiKey("geheim".into())).contains("geheim"));
    }

    #[test]
    fn bucket_parses() {
        let json = r#"{"id":["3fa85f64-5717-4562-b3fc-2c963f66afa6"],"ownerId":["x"],"ratio":[1.5],
            "isFavorite":[true],"visibility":["timeline"],"isTrashed":[false],"isImage":[true],
            "thumbhash":[null],"createdAt":["x"],"fileCreatedAt":["2024-01-01T10:00:00.000Z"],
            "localOffsetHours":[5.5],"duration":[null],"stack":[["a","3"]],"projectionType":[null],
            "livePhotoVideoId":[null]}"#;
        let b: TimeBucketAssets = serde_json::from_str(json).unwrap();
        assert_eq!(b.stack[0].as_ref().unwrap().1, "3");
    }
}
