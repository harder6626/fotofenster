//! Lokaler Cache: SQLite (WAL) für Metadaten, Dateien für Bilder.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Bei Änderungen an [`Photo`] erhöhen: der alte Cache wird dann verworfen.
const SCHEMA: i32 = 1;

pub const DEFAULT_LIMIT: u64 = 5 * 1024 * 1024 * 1024;

/// Ein Foto oder Video in der Zeitleiste, so klein wie möglich.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Photo {
    pub id: Uuid,
    /// Breite durch Höhe.
    pub ratio: f32,
    /// Aufnahmezeit am Ort der Aufnahme, Sekunden seit 1970.
    pub local_time: i64,
    pub duration_ms: u32,
    pub stack_count: u16,
    pub is_video: bool,
    pub is_favorite: bool,
    pub is_panorama: bool,
    pub live_video: Option<Uuid>,
    pub thumbhash: Vec<u8>,
    /// Aus dem gesperrten Ordner: nie auf der Festplatte ablegen.
    #[serde(skip)]
    pub private: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Month {
    pub key: String,
    pub count: u32,
    /// Daten liegen im Cache.
    pub cached: bool,
    /// Größer als 0: veraltet, neu laden. Zählt jede gemeldete Änderung, damit eine Änderung
    /// während eines laufenden Abrufs nicht verloren geht.
    pub stale: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cache-Datenbank: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("Cache-Datei: {0}")]
    Io(#[from] std::io::Error),
    #[error("Cache-Format: {0}")]
    Format(#[from] postcard::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

pub struct Cache {
    db: Mutex<Connection>,
    files: PathBuf,
    /// Seit dem letzten Aufräumen benutzte Dateien; `Some` = neu geschrieben (Größe).
    touched: Mutex<HashMap<String, Option<u64>>>,
    limit: AtomicU64,
    tmp: AtomicU32,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Cache {
    pub fn open(dir: &Path) -> Result<Self> {
        let files = dir.join("bilder");
        fs::create_dir_all(&files)?;
        let db = Connection::open(dir.join("cache.sqlite"))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        let version: i32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != SCHEMA {
            db.execute_batch("DROP TABLE IF EXISTS months;")?;
            db.pragma_update(None, "user_version", SCHEMA)?;
        }
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS months(
                key TEXT PRIMARY KEY, pos INTEGER NOT NULL, count INTEGER NOT NULL,
                stale INTEGER NOT NULL DEFAULT 0, data BLOB);
             CREATE TABLE IF NOT EXISTS files(
                name TEXT PRIMARY KEY, size INTEGER NOT NULL, used INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS files_used ON files(used);",
        )?;
        Ok(Self {
            db: Mutex::new(db),
            files,
            touched: Mutex::default(),
            limit: AtomicU64::new(DEFAULT_LIMIT),
            tmp: AtomicU32::new(0),
        })
    }

    pub fn set_limit(&self, bytes: u64) {
        self.limit.store(bytes, Ordering::Relaxed);
    }

    // ---- Zeitleiste ----

    pub fn months(&self) -> Result<Vec<Month>> {
        let db = self.db.lock().unwrap();
        let mut q =
            db.prepare_cached("SELECT key, count, data IS NOT NULL, stale FROM months ORDER BY pos")?;
        let rows = q.query_map([], |r| {
            Ok(Month { key: r.get(0)?, count: r.get(1)?, cached: r.get(2)?, stale: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Übernimmt die Monatsliste des Servers. Monate mit anderer Anzahl werden als veraltet markiert.
    pub fn set_months(&self, months: &[(String, u32)]) -> Result<Vec<Month>> {
        {
            let mut db = self.db.lock().unwrap();
            let tx = db.transaction()?;
            tx.execute("UPDATE months SET pos = -1", [])?;
            {
                let mut q = tx.prepare(
                    "INSERT INTO months(key, pos, count) VALUES(?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET pos = ?2, stale = stale + (count <> ?3), count = ?3",
                )?;
                for (i, (key, count)) in months.iter().enumerate() {
                    q.execute(params![key, i as i64, count])?;
                }
            }
            tx.execute("DELETE FROM months WHERE pos = -1", [])?;
            tx.commit()?;
        }
        self.months()
    }

    pub fn month(&self, key: &str) -> Result<Option<Vec<Photo>>> {
        let blob: Option<Option<Vec<u8>>> = {
            let db = self.db.lock().unwrap();
            let mut q = db.prepare_cached("SELECT data FROM months WHERE key = ?1")?;
            q.query_row([key], |r| r.get(0)).optional()?
        };
        Ok(match blob.flatten() {
            Some(b) => Some(postcard::from_bytes(&b)?),
            None => None,
        })
    }

    /// `seen` ist der Wert von [`Month::stale`] vor dem Abruf.
    /// Gibt `true` zurück, wenn der Monat inzwischen erneut geändert wurde.
    pub fn put_month(&self, key: &str, photos: &[Photo], seen: u32) -> Result<bool> {
        let blob = postcard::to_stdvec(photos)?;
        let db = self.db.lock().unwrap();
        // `count` bleibt die Zahl der Monatsliste, damit der Abgleich Änderungen erkennt.
        let mut q = db.prepare_cached(
            "UPDATE months SET data = ?2, stale = CASE WHEN stale = ?3 THEN 0 ELSE stale END
             WHERE key = ?1 RETURNING stale",
        )?;
        let stale: Option<u32> = q.query_row(params![key, blob, seen], |r| r.get(0)).optional()?;
        Ok(stale.unwrap_or(0) > 0)
    }

    pub fn mark_stale<'a>(&self, keys: impl IntoIterator<Item = &'a str>) -> Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for key in keys {
            tx.execute("UPDATE months SET stale = stale + 1 WHERE key = ?1", [key])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn mark_all_stale(&self) -> Result<()> {
        self.db.lock().unwrap().execute("UPDATE months SET stale = stale + 1", [])?;
        Ok(())
    }

    // ---- Dateien ----

    fn path(&self, name: &str) -> PathBuf {
        self.files.join(&name[..2]).join(name)
    }

    /// `name` braucht mindestens zwei ASCII-Zeichen am Anfang (bei uns immer eine UUID).
    pub fn read_file(&self, name: &str) -> Option<Vec<u8>> {
        let data = fs::read(self.path(name)).ok()?;
        self.touched.lock().unwrap().entry(name.to_owned()).or_insert(None);
        Some(data)
    }

    pub fn write_file(&self, name: &str, data: &[u8]) -> Result<()> {
        let path = self.path(name);
        fs::create_dir_all(path.parent().expect("hat Ordner"))?;
        // Erst daneben schreiben, dann umbenennen: nie halbe Dateien im Cache.
        let n = self.tmp.fetch_add(1, Ordering::Relaxed);
        let tmp = self.files.join(format!("tmp-{}-{n}", std::process::id()));
        fs::write(&tmp, data)?;
        fs::rename(&tmp, &path)?;
        self.touched.lock().unwrap().insert(name.to_owned(), Some(data.len() as u64));
        Ok(())
    }

    /// Entfernt alle Bilder dieser Fotos von der Platte; Dateinamen beginnen mit der Foto-ID.
    pub fn remove_photos(&self, ids: &HashSet<String>) -> Result<()> {
        let listed = |name: &str| name.get(..36).is_some_and(|id| ids.contains(id));
        self.touched.lock().unwrap().retain(|name, _| !listed(name));
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for dir in ids.iter().filter_map(|id| id.get(..2)).collect::<HashSet<_>>() {
            for entry in fs::read_dir(self.files.join(dir)).into_iter().flatten().flatten() {
                let name = entry.file_name();
                if let Some(name) = name.to_str().filter(|n| listed(n)) {
                    fs::remove_file(entry.path())?;
                    tx.execute("DELETE FROM files WHERE name = ?1", [name])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Schreibt Nutzungszeiten weg und löscht die am längsten unbenutzten Dateien über dem Limit.
    pub fn maintain(&self) -> Result<()> {
        let touched = std::mem::take(&mut *self.touched.lock().unwrap());
        let mut db = self.db.lock().unwrap();
        if !touched.is_empty() {
            let time = now();
            let tx = db.transaction()?;
            {
                let mut add = tx.prepare(
                    "INSERT INTO files(name, size, used) VALUES(?1, ?2, ?3)
                     ON CONFLICT(name) DO UPDATE SET size = ?2, used = ?3",
                )?;
                let mut touch = tx.prepare("UPDATE files SET used = ?2 WHERE name = ?1")?;
                for (name, size) in touched {
                    match size {
                        Some(size) => add.execute(params![name, size as i64, time])?,
                        None => touch.execute(params![name, time])?,
                    };
                }
            }
            tx.commit()?;
        }
        let total: i64 = db.query_row("SELECT COALESCE(SUM(size), 0) FROM files", [], |r| r.get(0))?;
        let limit = self.limit.load(Ordering::Relaxed) as i64;
        if total <= limit {
            return Ok(());
        }
        let mut excess = total - limit / 10 * 9;
        let mut victims = Vec::new();
        {
            let mut q = db.prepare("SELECT name, size FROM files ORDER BY used")?;
            let mut rows = q.query([])?;
            while excess > 0 {
                let Some(r) = rows.next()? else { break };
                victims.push(r.get::<_, String>(0)?);
                excess -= r.get::<_, i64>(1)?;
            }
        }
        let tx = db.transaction()?;
        for name in victims {
            let _ = fs::remove_file(self.path(&name));
            tx.execute("DELETE FROM files WHERE name = ?1", [name])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Beim Abmelden: alle lokalen Fotos und Metadaten entfernen.
    pub fn clear(&self) -> Result<()> {
        self.touched.lock().unwrap().clear();
        let db = self.db.lock().unwrap();
        db.execute_batch("DELETE FROM months; DELETE FROM files;")?;
        fs::remove_dir_all(&self.files)?;
        fs::create_dir_all(&self.files)?;
        db.execute_batch("VACUUM;")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(n: u128) -> Photo {
        Photo {
            id: Uuid::from_u128(n),
            ratio: 1.5,
            local_time: n as i64,
            duration_ms: 0,
            stack_count: 0,
            is_video: false,
            is_favorite: false,
            is_panorama: false,
            live_video: None,
            thumbhash: vec![1, 2, 3],
            private: false,
        }
    }

    #[test]
    fn months_roundtrip_and_stale() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::open(dir.path()).unwrap();
        let list = [("2024-02-01".to_owned(), 2), ("2024-01-01".to_owned(), 1)];
        let m = c.set_months(&list).unwrap();
        assert_eq!(m[0].key, "2024-02-01");
        assert!(!m[0].cached);

        c.put_month("2024-02-01", &[photo(1), photo(2)], 0).unwrap();
        assert_eq!(c.month("2024-02-01").unwrap().unwrap(), vec![photo(1), photo(2)]);
        assert!(c.month("2024-01-01").unwrap().is_none());

        // Gleiche Anzahl: bleibt frisch. Andere Anzahl: veraltet. Fehlt: gelöscht.
        assert_eq!(c.set_months(&list).unwrap()[0].stale, 0);
        let m = c.set_months(&[("2024-02-01".to_owned(), 3)]).unwrap();
        assert_eq!(m.len(), 1);
        assert!(m[0].stale == 1 && m[0].cached);
        // Änderung während des Abrufs: bleibt veraltet.
        c.mark_stale(["2024-02-01"]).unwrap();
        assert!(c.put_month("2024-02-01", &[photo(1)], 1).unwrap());
        assert!(!c.put_month("2024-02-01", &[photo(1)], 2).unwrap());
        assert_eq!(c.months().unwrap()[0].stale, 0);
    }

    #[test]
    fn oldest_files_are_evicted() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::open(dir.path()).unwrap();
        c.write_file("aa-alt", &[0; 600]).unwrap();
        c.maintain().unwrap();
        c.db.lock().unwrap().execute("UPDATE files SET used = 1", []).unwrap();
        c.write_file("bb-neu", &[0; 600]).unwrap();
        c.set_limit(1000);
        c.maintain().unwrap();
        assert!(c.read_file("aa-alt").is_none());
        assert!(c.read_file("bb-neu").is_some());
    }

    #[test]
    fn locked_photos_leave_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::open(dir.path()).unwrap();
        let (gone, kept) = (Uuid::from_u128(1).to_string(), Uuid::from_u128(2).to_string());
        for id in [&gone, &kept] {
            c.write_file(&format!("{id}-t-1"), b"klein").unwrap();
            c.write_file(&format!("{id}-p-1"), b"gross").unwrap();
        }
        c.maintain().unwrap();
        c.remove_photos(&HashSet::from([gone.clone()])).unwrap();
        assert!(c.read_file(&format!("{gone}-t-1")).is_none());
        assert!(c.read_file(&format!("{gone}-p-1")).is_none());
        assert!(c.read_file(&format!("{kept}-t-1")).is_some());
    }

    #[test]
    fn clear_removes_everything() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::open(dir.path()).unwrap();
        c.set_months(&[("2024-02-01".to_owned(), 1)]).unwrap();
        c.write_file("aa-x", b"bild").unwrap();
        c.clear().unwrap();
        assert!(c.months().unwrap().is_empty());
        assert!(c.read_file("aa-x").is_none());
    }
}
