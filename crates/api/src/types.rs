//! Nur die Felder aus der OpenAPI-Spezifikation (spec/), die die App wirklich braucht.

use serde::Deserialize;
use uuid::Uuid;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginResponse {
    pub access_token: String,
    pub user_id: Uuid,
    pub user_email: String,
    pub name: Option<String>,
}

/// Ein Konto. Die Angaben zu Speicher und Rechten gibt es nur beim eigenen Konto.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub name: Option<String>,
    #[serde(default)]
    pub is_admin: bool,
    #[serde(default)]
    pub profile_image_path: Option<String>,
    #[serde(default)]
    pub avatar_color: String,
    #[serde(default)]
    pub profile_changed_at: String,
    #[serde(default)]
    pub quota_size_in_bytes: Option<u64>,
    #[serde(default)]
    pub quota_usage_in_bytes: Option<u64>,
}

impl User {
    pub fn label(&self) -> &str {
        self.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(&self.email)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    pub disk_size_raw: u64,
    pub disk_use_raw: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct About {
    pub version: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub trash_days: u32,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Shown {
    pub enabled: bool,
    pub sidebar_web: bool,
}

/// Was der Nutzer in der Weboberfläche für die Seitenleiste eingestellt hat.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub people: Shown,
    pub folders: Shown,
    pub memories: Shown,
    pub shared_links: Shown,
    pub tags: Shown,
    pub ratings: Shown,
    pub recently_added: Shown,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AlbumUser {
    pub user: User,
    pub role: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    pub id: Uuid,
    pub album_name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub album_thumbnail_asset_id: Option<Uuid>,
    pub shared: bool,
    #[serde(default)]
    pub album_users: Vec<AlbumUser>,
    pub asset_count: u32,
    #[serde(default)]
    pub end_date: Option<String>,
    #[serde(default)]
    pub start_date: Option<String>,
    pub updated_at: String,
    #[serde(default)]
    pub is_activity_enabled: bool,
}

impl Album {
    /// Der Server nennt den Besitzer immer zuerst.
    pub fn owner(&self) -> Option<&User> {
        self.album_users.first().map(|u| &u.user)
    }

    pub fn can_edit(&self, me: Uuid) -> bool {
        self.album_users.iter().any(|u| u.user.id == me && u.role != "viewer")
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExploreItem {
    pub value: String,
    pub data: Asset,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExploreField {
    pub field_name: String,
    pub items: Vec<ExploreItem>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub items: Vec<Asset>,
    #[serde(default)]
    pub next_page: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchResult {
    pub assets: Found,
}

/// Wonach gesucht wird.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Search {
    /// Bildinhalt, z. B. „Hund am Strand“.
    Smart(String),
    FileName(String),
    Description(String),
    City(String),
    Large,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockStatus {
    pub pin_code: bool,
    pub is_elevated: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub id: Uuid,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub read_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: Uuid,
    pub updated_at: String,
    pub current: bool,
    #[serde(rename = "deviceOS")]
    pub device_os: Option<String>,
    pub device_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Counts {
    pub images: u64,
    pub videos: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub user_name: String,
    pub photos: u64,
    pub videos: u64,
    pub usage: u64,
    pub quota_size_in_bytes: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStats {
    pub photos: u64,
    pub videos: u64,
    pub usage: u64,
    pub usage_by_user: Vec<Usage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QueueCounts {
    pub active: u64,
    pub failed: u64,
    pub waiting: u64,
    pub delayed: u64,
    pub paused: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Queue {
    pub name: String,
    pub is_paused: bool,
    pub statistics: QueueCounts,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MediaTypes {
    pub image: Vec<String>,
    pub video: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadCheck {
    /// `accept` oder `reject`
    pub action: String,
    #[serde(default)]
    pub asset_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UploadChecks {
    pub results: Vec<UploadCheck>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Uploaded {
    pub id: Uuid,
    /// `created` oder `duplicate`
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeBucket {
    /// Immer der Monatserste, z. B. `2024-01-01`.
    pub time_bucket: String,
    pub count: u32,
}

/// Spaltenweise Antwort von `/timeline/bucket`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeBucketAssets {
    pub id: Vec<Uuid>,
    pub ratio: Vec<f64>,
    pub is_favorite: Vec<bool>,
    pub is_image: Vec<bool>,
    pub thumbhash: Vec<Option<String>>,
    pub file_created_at: Vec<String>,
    pub local_offset_hours: Vec<f64>,
    pub duration: Vec<Option<u32>>,
    #[serde(default)]
    pub stack: Vec<Option<(String, String)>>,
    pub projection_type: Vec<Option<String>>,
    pub live_photo_video_id: Vec<Option<Uuid>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: Uuid,
    pub original_file_name: String,
    #[serde(default)]
    pub original_mime_type: Option<String>,
    pub original_path: String,
    pub local_date_time: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    #[serde(default)]
    pub exif_info: Option<Exif>,
    #[serde(default)]
    pub people: Vec<Person>,
    /// `IMAGE` oder `VIDEO`
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub thumbhash: Option<String>,
    #[serde(default)]
    pub duration: Option<u32>,
    #[serde(default)]
    pub live_photo_video_id: Option<Uuid>,
    #[serde(default)]
    pub is_favorite: bool,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    /// Aufnahmezeit in Weltzeit; der Abstand zu `local_date_time` ist die Zeitzone.
    #[serde(default)]
    pub file_created_at: String,
    #[serde(default)]
    pub stack: Option<Stack>,
    #[serde(default)]
    pub tags: Vec<Tag>,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub is_edited: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stack {
    pub id: Uuid,
    pub primary_asset_id: Uuid,
    pub asset_count: u16,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: Uuid,
    /// Ganzer Name mit Oberbegriffen, z. B. `Reisen/Italien`.
    pub value: String,
    pub name: String,
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Exif {
    pub make: Option<String>,
    pub model: Option<String>,
    pub exif_image_width: Option<u32>,
    pub exif_image_height: Option<u32>,
    pub file_size_in_byte: Option<u64>,
    pub time_zone: Option<String>,
    pub lens_model: Option<String>,
    pub f_number: Option<f64>,
    pub focal_length: Option<f64>,
    pub iso: Option<i64>,
    pub exposure_time: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
    pub description: Option<String>,
    pub rating: Option<u8>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub id: Uuid,
    pub name: Option<String>,
    #[serde(default)]
    pub birth_date: Option<String>,
    #[serde(default)]
    pub is_hidden: bool,
    /// Ändert sich auch mit dem Porträt, daher gut als Versionsangabe.
    #[serde(default)]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct People {
    pub people: Vec<Person>,
    #[serde(default)]
    pub has_next_page: bool,
}

/// Ein erkanntes Gesicht auf einem Foto, mit oder ohne zugeordnete Person.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Face {
    pub id: Uuid,
    pub image_width: f32,
    pub image_height: f32,
    pub bounding_box_x1: f32,
    pub bounding_box_x2: f32,
    pub bounding_box_y1: f32,
    pub bounding_box_y2: f32,
    pub person: Option<Person>,
}

/// Aufnahmeort eines Fotos.
#[derive(Debug, Clone, Deserialize)]
pub struct Marker {
    pub id: Uuid,
    pub lat: f64,
    pub lon: f64,
    pub city: Option<String>,
    pub country: Option<String>,
}

/// Welche Fotos eine Zeitleiste zeigt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scope {
    All,
    Person(Uuid),
    /// Westen, Süden, Osten, Norden in Grad.
    Area([f64; 4]),
    Favorites,
    Archive,
    Trash,
    Locked,
    Album(Uuid),
    Partner(Uuid),
    Tag(Uuid),
    /// Alle Fotos, nach dem Hochladen sortiert.
    Recent,
    /// Feste Liste, z. B. Suchergebnisse.
    List,
}

/// Änderungen an einer Person; `None` lässt den Wert, wie er ist.
#[derive(Debug, Clone, Default)]
pub struct PersonChange {
    /// Leer = Name entfernen.
    pub name: Option<String>,
    /// `2001-12-31`, leer = Geburtstag entfernen.
    pub birth_date: Option<String>,
    pub hidden: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BulkResult {
    pub success: bool,
}

/// Eine Zeile aus `/sync/stream`.
#[derive(Debug, Clone, Deserialize)]
pub struct SyncLine {
    #[serde(rename = "type")]
    pub kind: String,
    pub ack: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncAsset {
    pub id: Uuid,
    pub thumbhash: Option<String>,
    pub local_date_time: Option<String>,
    pub deleted_at: Option<String>,
    pub is_favorite: bool,
    pub visibility: String,
    pub stack_id: Option<String>,
}
