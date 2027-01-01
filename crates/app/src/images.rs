//! Bilder laden, dekodieren und als GPU-Texturen halten.
//!
//! Die Ansichten fragen jedes Bild pro Frame an ([`Images::get`]). Was nicht mehr angefragt
//! wird, wird abgebrochen. Dekodiert wird nur im rayon-Pool, nie im UI-Thread.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{Color32, ColorImage, Context, TextureFilter, TextureHandle, TextureId, TextureOptions};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use immich_api::types::{Person, User};
use immich_api::{Client, ThumbSize};
use immich_cache::{Cache, Photo};
use tokio::sync::{Semaphore, oneshot};
use tokio::task::AbortHandle;
use uuid::Uuid;

use crate::backend::{Backend, Msg};

const PARALLEL_DOWNLOADS: usize = 16;
const MAX_JOBS: usize = 64;
/// Grafikspeicher für Texturen.
const GPU_BUDGET: usize = 400 * 1024 * 1024;
/// So viel wird pro Frame höchstens zur GPU geschickt, damit kein Ruckler entsteht.
const UPLOAD_PER_FRAME: usize = 5 * 1024 * 1024;
const PLACEHOLDERS_PER_FRAME: usize = 64;
const MAX_SIDE: u32 = 8192;
const RETRY: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Placeholder,
    Thumb,
    Preview,
    Full,
    /// Vorschau ohne Drehen und Zuschneiden, für den Bild-Editor.
    Unedited,
    Face,
    /// Profilbild eines Nutzers.
    Avatar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub id: Uuid,
    pub kind: Kind,
    /// Ändert sich mit dem Bildinhalt (z. B. nach dem Drehen).
    version: u32,
    /// Nur im Speicher halten.
    private: bool,
}

impl Key {
    pub fn new(photo: &Photo, kind: Kind) -> Self {
        let mut h = DefaultHasher::new();
        photo.thumbhash.hash(&mut h);
        Self { id: photo.id, kind, version: h.finish() as u32, private: photo.private }
    }

    pub fn face(person: &Person) -> Self {
        let mut h = DefaultHasher::new();
        person.updated_at.hash(&mut h);
        Self { id: person.id, kind: Kind::Face, version: h.finish() as u32, private: false }
    }

    /// Vorschaubild, wenn nur die Foto-ID bekannt ist (Karte).
    pub fn cover(id: Uuid) -> Self {
        Self { id, kind: Kind::Thumb, version: 0, private: false }
    }

    pub fn avatar(user: &User) -> Self {
        let mut h = DefaultHasher::new();
        user.profile_changed_at.hash(&mut h);
        Self { id: user.id, kind: Kind::Avatar, version: h.finish() as u32, private: false }
    }

    /// Dateiname im Cache. Originale werden nicht gespeichert, sie sind zu groß.
    fn file(&self) -> Option<String> {
        if self.private {
            return None;
        }
        let kind = match self.kind {
            Kind::Thumb => 't',
            Kind::Preview => 'p',
            Kind::Face => 'g',
            Kind::Avatar => 'a',
            Kind::Full | Kind::Unedited | Kind::Placeholder => return None,
        };
        Some(format!("{}-{kind}-{:08x}", self.id, self.version))
    }
}

struct Texture {
    resolution: [usize; 2],
    handle: TextureHandle,
    bytes: usize,
    used: u64,
}

pub struct Images {
    backend: Arc<Backend>,
    downloads: Arc<Semaphore>,
    textures: HashMap<Key, Texture>,
    gpu_bytes: usize,
    jobs: HashMap<Key, AbortHandle>,
    failed: HashMap<Key, Instant>,
    decoded: VecDeque<(Key, ColorImage)>,
    wanted: Vec<Key>,
    wanted_set: HashSet<Key>,
    placeholders: usize,
    frame: u64,
}

impl Images {
    pub fn new(backend: Arc<Backend>) -> Self {
        Self {
            backend,
            downloads: Arc::new(Semaphore::new(PARALLEL_DOWNLOADS)),
            textures: HashMap::new(),
            gpu_bytes: 0,
            jobs: HashMap::new(),
            failed: HashMap::new(),
            decoded: VecDeque::new(),
            wanted: Vec::new(),
            wanted_set: HashSet::new(),
            placeholders: 0,
            frame: 1,
        }
    }

    pub fn clear(&mut self) {
        for (_, job) in self.jobs.drain() {
            job.abort();
        }
        self.textures.clear();
        self.gpu_bytes = 0;
        self.failed.clear();
        self.decoded.clear();
    }

    /// Vergisst alles aus dem gesperrten Ordner.
    pub fn forget_private(&mut self) {
        self.decoded.retain(|(k, _)| !k.private);
        let bytes = &mut self.gpu_bytes;
        self.textures.retain(|k, t| {
            if k.private {
                *bytes -= t.bytes;
            }
            !k.private
        });
    }

    /// Liefert die Textur oder merkt das Bild zum Laden vor. Reihenfolge = Wichtigkeit.
    pub fn get(&mut self, key: Key) -> Option<TextureId> {
        if let Some(t) = self.textures.get_mut(&key) {
            t.used = self.frame;
            return Some(t.handle.id());
        }
        if self.wanted_set.insert(key) {
            self.wanted.push(key);
        }
        None
    }

    /// Größe eines geladenen Bildes in Pixeln.
    pub fn resolution(&self, key: Key) -> [usize; 2] {
        self.textures.get(&key).map_or([1, 1], |t| t.resolution)
    }

    /// Winzige Vorschau aus dem ThumbHash, sofort verfügbar.
    pub fn placeholder(&mut self, ctx: &Context, photo: &Photo) -> Option<TextureId> {
        let key = Key::new(photo, Kind::Placeholder);
        if let Some(t) = self.textures.get_mut(&key) {
            t.used = self.frame;
            return Some(t.handle.id());
        }
        if photo.thumbhash.len() < 5 {
            return None;
        }
        if self.placeholders >= PLACEHOLDERS_PER_FRAME {
            ctx.request_repaint();
            return None;
        }
        self.placeholders += 1;
        let hash = photo.thumbhash.clone();
        // Das Crate prüft Längen nicht; ein kaputter Hash darf die App nicht beenden.
        let (w, h, rgba) = std::panic::catch_unwind(|| thumbhash::thumb_hash_to_rgba(&hash)).ok()?.ok()?;
        let image = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
        Some(self.insert(ctx, key, image))
    }

    fn insert(&mut self, ctx: &Context, key: Key, image: ColorImage) -> TextureId {
        let bytes = image.pixels().len() * 4;
        let resolution = image.resolution();
        let options = TextureOptions { magnification: TextureFilter::Linear, ..TextureOptions::LINEAR };
        let handle = ctx.load_texture("bild", image, options);
        let id = handle.id();
        self.gpu_bytes += bytes;
        let old = self.textures.insert(key, Texture { resolution, handle, bytes, used: self.frame });
        if let Some(old) = old {
            self.gpu_bytes -= old.bytes;
        }
        id
    }

    /// Ergebnis eines Lade-Auftrags.
    pub fn finished(&mut self, key: Key, image: Option<ColorImage>) {
        self.jobs.remove(&key);
        match image {
            Some(image) => self.decoded.push_back((key, image)),
            None => {
                self.failed.insert(key, Instant::now());
                self.backend.ctx.request_repaint_after(RETRY);
            }
        }
    }

    /// Zahl der echten Bilder auf der GPU (für Messungen).
    #[cfg(feature = "devtools")]
    pub fn shown(&self) -> usize {
        self.textures.keys().filter(|k| k.kind != Kind::Placeholder).count()
    }

    /// Nach Wiederherstellung der Verbindung sofort neu versuchen.
    pub fn retry_failed(&mut self) {
        self.failed.clear();
    }

    /// Am Anfang jedes Frames: fertige Bilder zur GPU schicken.
    pub fn begin_frame(&mut self, ctx: &Context) {
        self.frame += 1;
        self.placeholders = 0;
        self.wanted.clear();
        self.wanted_set.clear();
        let mut budget = UPLOAD_PER_FRAME;
        while let Some((_, image)) = self.decoded.front() {
            let size = image.pixels().len() * 4;
            if size > budget && budget < UPLOAD_PER_FRAME {
                ctx.request_repaint();
                break;
            }
            budget = budget.saturating_sub(size);
            if let Some((key, image)) = self.decoded.pop_front() {
                self.insert(ctx, key, image);
            }
        }
    }

    /// Am Ende jedes Frames: Unnötiges abbrechen, Neues starten, alte Texturen freigeben.
    pub fn end_frame(&mut self) {
        let wanted = &self.wanted_set;
        self.jobs.retain(|key, job| {
            let keep = wanted.contains(key);
            if !keep {
                job.abort();
            }
            keep
        });
        let waiting: HashSet<Key> = self.decoded.iter().map(|(k, _)| *k).collect();
        for i in 0..self.wanted.len() {
            if self.jobs.len() >= MAX_JOBS {
                break;
            }
            let key = self.wanted[i];
            if self.jobs.contains_key(&key)
                || waiting.contains(&key)
                || self.failed.get(&key).is_some_and(|t| t.elapsed() < RETRY)
            {
                continue;
            }
            self.start(key);
        }
        if self.gpu_bytes > GPU_BUDGET {
            self.evict();
        }
    }

    fn evict(&mut self) {
        let mut old: Vec<_> =
            self.textures.iter().filter(|(_, t)| t.used < self.frame).map(|(k, t)| (t.used, *k)).collect();
        old.sort_unstable_by_key(|(used, _)| *used);
        for (_, key) in old {
            if self.gpu_bytes < GPU_BUDGET / 10 * 8 {
                break;
            }
            if let Some(t) = self.textures.remove(&key) {
                self.gpu_bytes -= t.bytes;
            }
        }
    }

    fn start(&mut self, key: Key) {
        let backend = self.backend.clone();
        let downloads = self.downloads.clone();
        let epoch = backend.epoch();
        let task = self.backend.spawn(async move {
            let image = load(&backend, &downloads, key, epoch).await;
            backend.send_for(epoch, Msg::Image(key, image));
        });
        self.jobs.insert(key, task);
    }
}

async fn load(backend: &Arc<Backend>, downloads: &Semaphore, key: Key, epoch: u64) -> Option<ColorImage> {
    let cache = backend.cache.clone();
    if key.file().is_some()
        && let Some(image) = on_pool(move || read_cached(&cache, key)).await
    {
        return Some(image);
    }
    // Ohne Anmeldung (Start, offline) gibt es nur den Cache.
    let client = backend.client()?;
    let data = {
        let _permit = downloads.acquire().await.ok()?;
        download(&client, key).await.ok()?
    };
    let backend = backend.clone();
    on_pool(move || {
        let image = decode(&data)?;
        if let Some(file) = key.file()
            && backend.epoch() == epoch
            && let Err(e) = backend.cache.write_file(&file, &data)
        {
            eprintln!("{e}");
        }
        Some(image)
    })
    .await
}

pub fn read_cached(cache: &Cache, key: Key) -> Option<ColorImage> {
    decode(&cache.read_file(&key.file()?)?)
}

async fn download(client: &Client, key: Key) -> immich_api::Result<bytes::Bytes> {
    match key.kind {
        Kind::Face => client.person_thumbnail(key.id).await,
        Kind::Avatar => client.profile_image(key.id).await,
        Kind::Preview => client.thumbnail(key.id, ThumbSize::Preview).await,
        Kind::Unedited => client.unedited(key.id).await,
        Kind::Full => client.thumbnail(key.id, ThumbSize::Fullsize).await,
        Kind::Thumb | Kind::Placeholder => client.thumbnail(key.id, ThumbSize::Thumbnail).await,
    }
}

/// Führt Rechenarbeit im rayon-Pool aus; übersprungen, wenn der Auftrag abgebrochen wurde.
async fn on_pool<T: Send + 'static>(f: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    let (tx, rx) = oneshot::channel();
    rayon::spawn_fifo(move || {
        if !tx.is_closed() {
            // Kaputte Bilddateien dürfen die App nicht beenden.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok().flatten();
            let _ = tx.send(result);
        }
    });
    rx.await.ok().flatten()
}

fn decode(data: &[u8]) -> Option<ColorImage> {
    let (image, orientation) = if data.starts_with(&[0xff, 0xd8]) {
        decode_jpeg(data)?
    } else {
        let mut decoder =
            ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?.into_decoder().ok()?;
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        (DynamicImage::from_decoder(decoder).ok()?.into_rgba8(), orientation)
    };
    let mut image = DynamicImage::ImageRgba8(image);
    if image.width().max(image.height()) > MAX_SIDE {
        image = image.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle);
    }
    image.apply_orientation(orientation);
    let image = image.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let pixels = image
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
        .collect();
    Some(ColorImage::new(size, pixels))
}

fn decode_jpeg(data: &[u8]) -> Option<(RgbaImage, Orientation)> {
    use zune_jpeg::JpegDecoder;
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;

    let options = DecoderOptions::new_fast()
        .set_max_width(1 << 15)
        .set_max_height(1 << 15)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options);
    let pixels = decoder.decode().ok()?;
    let (w, h) = decoder.dimensions()?;
    let orientation =
        decoder.exif().and_then(|e| Orientation::from_exif_chunk(e)).unwrap_or(Orientation::NoTransforms);
    Some((RgbaImage::from_raw(w as u32, h as u32, pixels)?, orientation))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(format: image::ImageFormat) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(40, 20, image::Rgb([200, 30, 30]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn decodes_server_formats() {
        for format in [image::ImageFormat::Jpeg, image::ImageFormat::WebP, image::ImageFormat::Png] {
            let img = decode(&encoded(format)).unwrap();
            assert_eq!(img.resolution(), [40, 20], "{format:?}");
            assert!(img.pixels()[0].r() > 180, "{format:?}");
        }
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(decode(b"\xff\xd8kaputt").is_none());
        assert!(decode(b"<html>").is_none());
    }
}
