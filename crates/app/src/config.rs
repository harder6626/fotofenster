//! Einstellungen (Datei) und Zugangsdaten (macOS-Schlüsselbund).

use std::path::PathBuf;

use immich_api::Auth;
use serde::{Deserialize, Serialize};

const SERVICE: &str = "Fotofenster";
/// So hieß die App früher.
const OLD_SERVICE: &str = "Immich Mac";

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: String,
    /// Leer = nicht angemeldet.
    pub account: String,
    pub api_key_login: bool,
    pub row_height: f32,
    pub info_open: bool,
    /// Immer dunkel (`true`) oder hell (`false`); leer = wie das System.
    pub dark: Option<bool>,
    /// Höchstgröße des Bilder-Zwischenspeichers in GB.
    pub cache_gb: u32,
    pub slideshow: Slideshow,
    /// Ordner, aus dem neue Fotos von selbst hochgeladen werden.
    pub watch: Option<Watch>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    pub folder: PathBuf,
    /// Gilt nur für dieses Konto, damit nach einem Wechsel nichts beim Falschen landet.
    pub owner: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Order {
    /// Von neu nach alt, wie in der Zeitleiste.
    Forward,
    Backward,
    Shuffle,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Slideshow {
    pub seconds: u32,
    pub order: Order,
    /// Bild füllt das Fenster, Ränder werden abgeschnitten.
    pub fill: bool,
    pub progress: bool,
    pub fade: bool,
    pub repeat: bool,
}

impl Default for Slideshow {
    fn default() -> Self {
        Self { seconds: 5, order: Order::Forward, fill: false, progress: true, fade: true, repeat: false }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server: String::new(),
            account: String::new(),
            api_key_login: false,
            row_height: 200.0,
            info_open: false,
            dark: None,
            cache_gb: 5,
            slideshow: Slideshow::default(),
            watch: None,
        }
    }
}

fn home(sub: &str) -> PathBuf {
    #[cfg(feature = "devtools")]
    if let Some(dir) = std::env::var_os("IMMICH_MAC_DIR") {
        return PathBuf::from(dir).join(sub.rsplit('/').nth(1).unwrap_or("x"));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(sub)
}

pub fn cache_dir() -> PathBuf {
    home("Library/Caches/Fotofenster")
}

pub fn downloads_dir() -> PathBuf {
    #[cfg(feature = "devtools")]
    if let Some(dir) = std::env::var_os("IMMICH_MAC_DIR") {
        return PathBuf::from(dir);
    }
    home("Downloads")
}

/// Merkliste des überwachten Ordners.
pub fn watch_file() -> PathBuf {
    home("Library/Application Support/Fotofenster").join("ordner.json")
}

fn config_file() -> PathBuf {
    home("Library/Application Support/Fotofenster").join("config.json")
}

/// Übernimmt den Ordner der früheren Version.
#[cfg_attr(feature = "devtools", allow(dead_code))]
fn move_old(place: &std::path::Path) {
    let (old, new) = (place.join("ImmichMac"), place.join("Fotofenster"));
    if old.is_dir()
        && !new.exists()
        && let Err(e) = std::fs::rename(&old, &new)
    {
        eprintln!("{}: {e}", old.display());
    }
}

impl Config {
    pub fn load() -> Self {
        #[cfg(not(feature = "devtools"))]
        for place in ["Library/Application Support", "Library/Caches"] {
            move_old(&home(place));
        }
        let text = std::fs::read(config_file()).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    pub fn save(&self) {
        let file = config_file();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self)
            && let Err(e) = std::fs::write(&file, json)
        {
            eprintln!("Einstellungen nicht gespeichert: {e}");
        }
    }

    /// Wem der Zugang gehört, z. B. für den Schlüsselbund.
    pub fn owner(&self) -> String {
        format!("{} @ {}", self.account, self.server)
    }

    /// Überwachter Ordner dieses Kontos.
    pub fn watched(&self) -> Option<&Watch> {
        self.watch.as_ref().filter(|w| w.owner == self.owner())
    }

    fn entry(&self, service: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(service, &self.owner()).map_err(|e| e.to_string())
    }

    /// Kann blockieren (Nachfrage von macOS), daher nie im UI-Thread aufrufen.
    pub fn load_auth(&self) -> Result<Auth, String> {
        #[cfg(feature = "devtools")]
        if let Ok(token) = std::env::var("IMMICH_MAC_TEST_TOKEN") {
            return Ok(Auth::Session(token));
        }
        let entry = self.entry(SERVICE)?;
        let secret = match entry.get_password() {
            Err(keyring::Error::NoEntry) => {
                // Zugang der früheren Version umziehen, damit niemand sich neu anmelden muss.
                let old = self.entry(OLD_SERVICE)?;
                let secret = old.get_password().map_err(|e| e.to_string())?;
                if entry.set_password(&secret).is_ok() {
                    let _ = old.delete_credential();
                }
                secret
            }
            other => other.map_err(|e| e.to_string())?,
        };
        Ok(if self.api_key_login { Auth::ApiKey(secret) } else { Auth::Session(secret) })
    }

    pub fn store_auth(&self, auth: &Auth) -> Result<(), String> {
        // Tests fassen den echten Schlüsselbund nicht an.
        #[cfg(feature = "devtools")]
        if std::env::var_os("IMMICH_MAC_TEST_TOKEN").is_some() {
            return Ok(());
        }
        let (Auth::Session(secret) | Auth::ApiKey(secret)) = auth;
        self.entry(SERVICE)?.set_password(secret).map_err(|e| e.to_string())
    }

    pub fn delete_auth(&self) {
        #[cfg(feature = "devtools")]
        if std::env::var_os("IMMICH_MAC_TEST_TOKEN").is_some() {
            return;
        }
        for service in [SERVICE, OLD_SERVICE] {
            if let Ok(entry) = self.entry(service) {
                let _ = entry.delete_credential();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_over_the_old_folder_once() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("ImmichMac"), dir.path().join("Fotofenster"));
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("config.json"), "alt").unwrap();
        move_old(dir.path());
        assert_eq!(std::fs::read_to_string(new.join("config.json")).unwrap(), "alt");
        assert!(!old.exists());
        // Was schon da ist, wird nie überschrieben.
        std::fs::create_dir(&old).unwrap();
        move_old(dir.path());
        assert!(old.exists() && new.join("config.json").exists());
    }
}
