//! Daten für die Verwaltungs- und Werkzeug-Seiten: einmal laden, merken, nach Änderungen auffrischen.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use immich_api::Client;
use serde_json::Value;

use crate::App;
use crate::backend::{Backend, Msg};

const RETRY: Duration = Duration::from_secs(15);

pub type Run = Box<dyn FnOnce(&mut App) + Send>;

#[derive(Default)]
struct Entry {
    value: Option<Arc<Value>>,
    loading: bool,
    stale: bool,
    used: bool,
    at: Option<Instant>,
    failed: Option<(Instant, String)>,
}

pub struct Store {
    backend: Arc<Backend>,
    entries: HashMap<String, Entry>,
}

impl Store {
    pub fn new(backend: Arc<Backend>) -> Self {
        Self { backend, entries: HashMap::new() }
    }

    /// Antwort auf `GET path`. Beim ersten Mal wird geladen; bis dahin `None`.
    /// Veraltete Daten bleiben sichtbar, bis die neuen da sind.
    pub fn get(&mut self, path: &str) -> Option<Arc<Value>> {
        self.load(path, "GET", path, None)
    }

    fn load(
        &mut self,
        key: &str,
        method: &'static str,
        path: &str,
        body: Option<&Value>,
    ) -> Option<Arc<Value>> {
        let e = self.entries.entry(key.to_owned()).or_default();
        e.used = true;
        let wait = e.failed.as_ref().is_some_and(|(t, _)| t.elapsed() < RETRY);
        if !e.loading && !wait && (e.value.is_none() || e.stale) && self.backend.client().is_some() {
            e.loading = true;
            e.stale = false;
            let (key, url, body) = (key.to_owned(), path.to_owned(), body.cloned());
            self.backend.fetch(
                move |c: Client| async move { c.call(method, &url, body.as_ref()).await },
                move |result| {
                    Msg::Run(Box::new(move |app| app.store.loaded(&key, result.map_err(|e| e.to_string()))))
                },
            );
        }
        e.value.clone()
    }

    /// Suchanfragen, die der Server nur als `POST` annimmt. Gemerkt unter `post:<Pfad> <Inhalt>`.
    pub fn post(&mut self, path: &str, body: &Value) -> Option<Arc<Value>> {
        self.load(&format!("post:{path} {body}"), "POST", path, Some(body))
    }

    /// Wie `get`, aber höchstens `every` alt, solange die Seite offen ist.
    pub fn live(&mut self, path: &str, every: Duration) -> Option<Arc<Value>> {
        if let Some(e) = self.entries.get_mut(path) {
            e.stale |= e.at.is_some_and(|t| t.elapsed() > every);
        }
        self.backend.ctx.request_repaint_after(every);
        self.get(path)
    }

    pub fn error(&self, path: &str) -> Option<&str> {
        let e = self.entries.get(path)?;
        e.failed.as_ref().filter(|_| e.value.is_none()).map(|(_, text)| text.as_str())
    }

    fn loaded(&mut self, path: &str, result: Result<Value, String>) {
        let Some(e) = self.entries.get_mut(path) else { return };
        e.loading = false;
        match result {
            Ok(value) => {
                e.value = Some(Arc::new(value));
                e.at = Some(Instant::now());
                e.failed = None;
            }
            Err(text) => {
                eprintln!("{path}: {text}");
                e.failed = Some((Instant::now(), text));
                self.backend.ctx.request_repaint_after(RETRY);
            }
        }
    }

    /// Alles, was mit `start` beginnt, beim nächsten Anzeigen neu laden.
    pub fn refresh(&mut self, start: &str) {
        for (path, e) in &mut self.entries {
            if path.starts_with(start) {
                e.stale = true;
                e.failed = None;
            }
        }
    }

    /// Beim Seitenwechsel: lange Ungenutztes vergessen, den Rest beim nächsten Mal auffrischen.
    pub fn expire(&mut self) {
        self.entries.retain(|_, e| std::mem::take(&mut e.used));
        self.refresh("");
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Schickt eine Änderung an den Server.
    pub fn call(&self, call: Call) {
        let Call { method, path, body, what, say, refresh, then, window } = call;
        self.backend.fetch(
            move |c: Client| async move { c.call(method, &path, body.as_ref()).await },
            move |result| {
                Msg::Run(Box::new(move |app| {
                    if let Some(w) = app.windows.iter_mut().find(|w| Some(w.id) == window) {
                        w.busy = false;
                    }
                    match result {
                        Ok(value) => {
                            app.windows.retain(|w| Some(w.id) != window);
                            refresh.iter().for_each(|r| app.store.refresh(r));
                            if let Some(text) = say {
                                app.say(text);
                            }
                            then.into_iter().for_each(|f| f(app, &value));
                        }
                        Err(e) => {
                            // Die Anzeige könnte schon umgeschaltet haben: echten Stand holen.
                            refresh.iter().for_each(|r| app.store.refresh(r));
                            app.say(format!("{what}: {e}"));
                        }
                    }
                }))
            },
        );
    }
}

type Then = Box<dyn FnOnce(&mut App, &Value) + Send>;

/// Eine Änderung auf dem Server samt dem, was danach passieren soll.
pub struct Call {
    method: &'static str,
    path: String,
    body: Option<Value>,
    /// Anfang der Fehlermeldung.
    what: &'static str,
    say: Option<String>,
    refresh: Vec<&'static str>,
    then: Vec<Then>,
    /// Fenster, das erst nach Erfolg zugeht.
    pub window: Option<u64>,
}

impl Call {
    fn new(method: &'static str, path: impl Into<String>, body: Option<Value>) -> Self {
        Self {
            method,
            path: path.into(),
            body,
            what: "Nicht geändert",
            say: None,
            refresh: Vec::new(),
            then: Vec::new(),
            window: None,
        }
    }

    pub fn post(path: impl Into<String>, body: Value) -> Self {
        Self::new("POST", path, (!body.is_null()).then_some(body))
    }

    pub fn put(path: impl Into<String>, body: Value) -> Self {
        Self::new("PUT", path, (!body.is_null()).then_some(body))
    }

    pub fn patch(path: impl Into<String>, body: Value) -> Self {
        Self::new("PATCH", path, Some(body))
    }

    pub fn delete(path: impl Into<String>) -> Self {
        Self::new("DELETE", path, None)
    }

    /// Löschen mit Angaben im Inhalt.
    pub fn delete_with(path: impl Into<String>, body: Value) -> Self {
        Self::new("DELETE", path, Some(body))
    }

    pub fn what(mut self, what: &'static str) -> Self {
        self.what = what;
        self
    }

    /// Hinweis nach Erfolg.
    pub fn say(mut self, text: impl Into<String>) -> Self {
        self.say = Some(text.into());
        self
    }

    pub fn refresh(mut self, start: &'static str) -> Self {
        self.refresh.push(start);
        self
    }

    pub fn then(mut self, f: impl FnOnce(&mut App, &Value) + Send + 'static) -> Self {
        self.then.push(Box::new(f));
        self
    }
}

/// Kurze Zugriffe auf JSON-Werte.
pub trait Json {
    fn text(&self, key: &str) -> &str;
    fn flag(&self, key: &str) -> bool;
    fn number(&self, key: &str) -> u64;
    fn list(&self, key: &str) -> &[Value];
}

impl Json for Value {
    fn text(&self, key: &str) -> &str {
        self[key].as_str().unwrap_or_default()
    }

    fn flag(&self, key: &str) -> bool {
        self[key].as_bool().unwrap_or_default()
    }

    fn number(&self, key: &str) -> u64 {
        self[key].as_u64().unwrap_or_default()
    }

    fn list(&self, key: &str) -> &[Value] {
        self[key].as_array().map(Vec::as_slice).unwrap_or_default()
    }
}

/// Fotos aus einer Server-Antwort; Unlesbares fehlt einfach.
pub fn photos(list: &[Value]) -> Vec<immich_cache::Photo> {
    list.iter()
        .filter_map(|v| serde_json::from_value::<immich_api::types::Asset>(v.clone()).ok())
        .map(|a| crate::sync::photo_from(&a))
        .collect()
}
