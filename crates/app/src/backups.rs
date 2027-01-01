//! Sicherung des ganzen Servers mit „FUTO Backups“, dem Dienst hinter „Sicherungen“ in Immich.
//! Der Wiederherstellungs-Schlüssel wird nur angezeigt, nie gespeichert.

use std::time::{Duration, Instant};

use eframe::egui::{Align, Layout, ProgressBar, RichText, ScrollArea, TextEdit, Ui};
use immich_api::with_query;
use serde_json::{Value, json};

use crate::pages::{card, centered};
use crate::store::{Call, Json};
use crate::theme::{self, icon};
use crate::view::{self, Cx, View, field};
use crate::{dates, pages};

const ROOT: &str = "futo-backups";
const STATUS: &str = "futo-backups/integrations/immich/status";
const SETUP: &str = "futo-backups/onboarding";
const KEY: &str = "futo-backups/onboarding/recovery-key";

/// Anmeldung bei FUTO: Der Server bekommt Zugang, sobald der Code auf der Anmeldeseite eingegeben ist.
struct Login {
    device: String,
    code: String,
    address: String,
    every: Duration,
    next: Instant,
}

#[derive(Default)]
pub struct Backups {
    login: Option<Login>,
    folder: Option<String>,
    key: Option<String>,
    /// Zur Probe noch einmal eingegeben.
    typed: String,
    noted: bool,
    import: bool,
    show_key: bool,
}

/// Nur Buchstaben und Ziffern zählen, Leerzeichen und Zeilen sind egal.
fn same_key(a: &str, b: &str) -> bool {
    let plain = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_uppercase();
    !plain(a).is_empty() && plain(a) == plain(b)
}

fn grouped(key: &str) -> String {
    let chars: Vec<char> = key.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_uppercase).collect();
    let words: Vec<String> = chars.chunks(4).map(|w| w.iter().collect()).collect();
    words.chunks(4).map(|l| l.join(" ")).collect::<Vec<_>>().join("\n")
}

fn refreshed(call: Call) -> Call {
    call.what("Sicherung").refresh(ROOT).then(|app, _| app.backend.sync_soon())
}

impl View for Backups {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some(setup) = cx.store.get(SETUP) else { return view::waiting(ui, cx, SETUP) };
        centered(ui, 760.0, |ui| match setup.text("status") {
            "error" => {
                ui.colored_label(
                    theme::of(ui).danger,
                    "Der Sicherungsdienst auf dem Server meldet einen Fehler:",
                );
                ui.label(setup.text("error"));
                if ui.button("Noch einmal versuchen").clicked() {
                    cx.store.refresh(ROOT);
                }
            }
            "ready" if setup.flag("requiresAuthentication") && !setup.flag("isAuthenticated") => {
                ui.label(
                    "Der Sicherungsdienst verlangt eine eigene Anmeldung. Das unterstützt die App noch nicht.",
                );
            }
            "ready" if setup.text("hasTelemetry") == "none" => self.telemetry(ui, cx),
            "ready" if !setup.flag("hasBackend") => self.storage(ui, cx),
            "ready" if !setup.flag("hasOnboardedKey") => self.recovery_key(ui, cx),
            "ready" => self.manage(ui, cx),
            _ => {
                cx.store.live(SETUP, Duration::from_secs(2));
                pages::hint(ui, "Der Sicherungsdienst startet gerade …");
            }
        });
    }
}

impl Backups {
    fn telemetry(&self, ui: &mut Ui, cx: &mut Cx) {
        card(ui, "Sicherung einrichten", |ui| {
            ui.label("Immich sichert mit „FUTO Backups“ deine Fotos verschlüsselt. Der Dienst ist noch in der Testphase (Beta).");
            ui.label("Solange die Testphase läuft, überträgt er Nutzungs- und Fehlerdaten an FUTO. Deine Dateien und dein Schlüssel gehören nicht dazu.");
            ui.add_space(10.0);
            if theme::primary_button(ui, "Einverstanden, weiter").clicked() {
                cx.call(refreshed(Call::post("futo-backups/onboarding/telemetry", Value::Null)));
            }
        });
    }

    fn storage(&mut self, ui: &mut Ui, cx: &mut Cx) {
        card(ui, "FUTO Cloud", |ui| {
            ui.label("Verschlüsselte Sicherung im Internet. Schützt auch bei Diebstahl oder Feuer. Du brauchst ein FUTO-Konto, für viel Speicherplatz auch ein Abo.");
            ui.add_space(8.0);
            self.cloud(ui, cx);
        });
        card(ui, "Ordner auf dem Server", |ui| {
            ui.label("Zum Beispiel eine angeschlossene Festplatte. Kostenlos, schützt aber nicht, wenn der ganze Server verloren geht.");
            ui.add_space(8.0);
            self.local(ui, cx);
        });
    }

    fn cloud(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some(login) = &mut self.login else {
            if theme::primary_button(ui, "Mit FUTO-Konto verbinden").clicked() {
                let call =
                    Call::post("futo-backups/auth/oidc/device/authorize", Value::Null).what("Anmeldung");
                cx.call(call.then(|app, start| {
                    let every = Duration::from_secs(start["interval"].as_u64().unwrap_or(5).max(2));
                    let full = start.text("verificationUriComplete");
                    let login = Login {
                        device: start.text("deviceCode").into(),
                        code: start.text("userCode").into(),
                        address: if full.is_empty() { start.text("verificationUri") } else { full }.into(),
                        every,
                        next: Instant::now() + every,
                    };
                    app.with_screen(|s: &mut Self| s.login = Some(login));
                }));
            }
            return;
        };
        ui.label("Melde dich auf dieser Seite an, auch am Handy möglich, und gib den Code ein:");
        ui.label(RichText::new(&login.code).monospace().size(24.0));
        ui.horizontal(|ui| {
            ui.label(RichText::new(&login.address).monospace().size(12.5));
            if theme::icon_button(ui, icon::COPY, "Adresse kopieren").clicked() {
                cx.copy(ui, login.address.clone());
            }
        });
        view::muted(
            ui,
            "Die Anmeldung gehört FUTO, deshalb geht sie nur auf deren Seite. Danach geht es hier weiter.",
        );
        let mut cancel = false;
        ui.horizontal(|ui| {
            if login.address.starts_with("https://") && ui.button("Anmeldeseite öffnen").clicked() {
                crate::open_in_system(login.address.as_ref(), false);
            }
            cancel = ui.button("Abbrechen").clicked();
        });
        if Instant::now() >= login.next {
            login.next = Instant::now() + login.every;
            let body = json!({ "deviceCode": login.device });
            let call = Call::post("futo-backups/auth/oidc/device/token", body).what("Anmeldung");
            cx.call(call.then(|app, answer| match answer.text("status") {
                "SUCCESS" => {
                    app.with_screen(|s: &mut Self| s.login = None);
                    app.store.refresh(ROOT);
                    app.say("FUTO-Konto verbunden.");
                }
                "FAILURE" => {
                    app.with_screen(|s: &mut Self| s.login = None);
                    app.say("Die Anmeldung wurde abgebrochen oder ist abgelaufen.");
                }
                "SLOW_DOWN" => app.with_screen(|s: &mut Self| {
                    if let Some(login) = &mut s.login {
                        login.every += Duration::from_secs(5);
                    }
                }),
                _ => {}
            }));
        }
        ui.ctx().request_repaint_after(login.every);
        if cancel {
            self.login = None;
        }
    }

    fn local(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some(folder) = &mut self.folder else {
            if ui.button("Ordner auswählen").clicked() {
                self.folder = Some("/".into());
            }
            return;
        };
        ui.add(TextEdit::singleline(folder).desired_width(f32::INFINITY));
        let path = with_query("futo-backups/fs", &[("path", folder)]);
        match cx.store.get(&path) {
            None => view::muted(ui, cx.store.error(&path).unwrap_or("Lädt …")),
            Some(list) => {
                let mut next = None;
                ScrollArea::vertical()
                    .id_salt("server-ordner")
                    .min_scrolled_height(200.0)
                    .max_height(200.0)
                    .show(ui, |ui| {
                        let parent = list.text("parent");
                        if !parent.is_empty()
                            && parent != folder
                            && ui.button("Übergeordneter Ordner").clicked()
                        {
                            next = Some(parent.to_owned());
                        }
                        for item in list.list("items").iter().filter(|i| i.flag("isDirectory")) {
                            let path = item.text("path");
                            let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path);
                            if theme::text_button(ui, icon::FOLDER, name).clicked() {
                                next = Some(path.to_owned());
                            }
                        }
                    });
                if let Some(next) = next {
                    *folder = next;
                }
            }
        }
        let ready = folder.len() > 1;
        ui.add_space(6.0);
        if ui.add_enabled_ui(ready, |ui| theme::primary_button(ui, "Diesen Ordner verwenden").clicked()).inner
        {
            cx.call(refreshed(Call::post("futo-backups/backend/local", json!({ "path": folder.trim() }))));
        }
    }

    /// Holt den Schlüssel erst, wenn er gebraucht wird, und nicht in den gemeinsamen Speicher.
    fn load_key(&mut self, ui: &mut Ui, cx: &mut Cx) -> Option<String> {
        if self.key.is_none() {
            view::muted(ui, "Lädt …");
            self.key = Some(String::new());
            cx.run(|app| {
                app.backend.fetch(
                    |c| async move { c.call("GET", KEY, None).await },
                    |answer| {
                        crate::backend::Msg::Run(Box::new(move |app| match answer {
                            Ok(v) => {
                                app.with_screen(|s: &mut Self| s.key = Some(v.text("recoveryKey").into()))
                            }
                            Err(e) => app.say(format!("Schlüssel: {e}")),
                        }))
                    },
                );
            });
        }
        self.key.clone().filter(|k| !k.is_empty())
    }

    fn recovery_key(&mut self, ui: &mut Ui, cx: &mut Cx) {
        card(ui, "Wiederherstellungs-Schlüssel", |ui| {
            if self.import {
                ui.label("Hast du schon eine Sicherung? Dann gib hier ihren Schlüssel ein.");
                field(ui, "Schlüssel", &mut self.typed);
                ui.horizontal(|ui| {
                    let ready = !self.typed.trim().is_empty();
                    if ui.add_enabled_ui(ready, |ui| theme::primary_button(ui, "Verwenden").clicked()).inner {
                        let call = Call::put(KEY, json!({ "recoveryKey": self.typed.trim() }));
                        cx.call(call.what("Schlüssel").then(|app, _| {
                            app.with_screen(|s: &mut Self| s.typed.clear());
                            app.store.call(refreshed(Call::post(KEY, Value::Null)));
                        }));
                    }
                    if ui.button("Zurück").clicked() {
                        self.import = false;
                        self.typed.clear();
                    }
                });
                return;
            }
            let c = theme::of(ui);
            ui.colored_label(
                c.warn,
                "Ohne diesen Schlüssel lässt sich die Sicherung NIE wieder öffnen, auch nicht durch FUTO.",
            );
            ui.label("Bewahre ihn außerhalb des Servers auf, z. B. in Bitwarden und auf Papier.");
            ui.add_space(8.0);
            let Some(key) = self.load_key(ui, cx) else { return };
            if !self.noted {
                ui.label(RichText::new(grouped(&key)).monospace().size(19.0));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if theme::primary_button(ui, "Ich habe ihn aufbewahrt").clicked() {
                        self.noted = true;
                    }
                    if ui.button("Kopieren").clicked() {
                        cx.copy(ui, grouped(&key).replace('\n', " "));
                    }
                    if ui.button("Ich habe schon einen Schlüssel").clicked() {
                        self.import = true;
                    }
                });
                return;
            }
            field(ui, "Gib ihn zur Probe noch einmal ein", &mut self.typed);
            let ready = same_key(&self.typed, &key);
            ui.horizontal(|ui| {
                if ui.add_enabled_ui(ready, |ui| theme::primary_button(ui, "Bestätigen").clicked()).inner {
                    cx.call(refreshed(Call::post(KEY, Value::Null)));
                    (self.key, self.noted) = (None, false);
                    self.typed.clear();
                }
                if ui.button("Schlüssel noch einmal zeigen").clicked() {
                    self.noted = false;
                }
            });
        });
    }

    fn manage(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some(status) = cx.store.live(STATUS, Duration::from_secs(3)) else {
            return view::waiting(ui, cx, STATUS);
        };
        let repository = &status["repository"];
        if !repository.is_object() {
            return first(ui, cx);
        }
        let id = repository.text("id").to_owned();
        if status["resticAvailable"] == false {
            ui.colored_label(
                theme::of(ui).danger,
                "Auf dem Server fehlt das Programm „restic“. So kann nichts gesichert werden.",
            );
        }
        card(ui, "Sicherung", |ui| {
            let metrics = &repository["metrics"];
            let last = metrics["lastBackup"].as_str().map_or("noch nie".into(), dates::short);
            ui.label(format!("Letzte Sicherung: {last}"));
            ui.label(format!("Größe: {}", theme::bytes(metrics.number("sizeBytes"))));
            let jobs = cx.store.live("futo-backups/jobs", Duration::from_secs(3));
            let jobs: &[Value] = jobs.as_deref().map_or(&[], |j| j.list("jobs"));
            let busy = jobs.iter().find(|j| matches!(j.text("status"), "running" | "queued"));
            match busy {
                Some(job) => {
                    let p = &job["progress"];
                    let done = p["percentDone"].as_f64().unwrap_or_default() as f32;
                    // Je nach Version kommt ein Anteil oder eine Prozentzahl.
                    let done = if done > 1.0 { done / 100.0 } else { done };
                    ui.add(ProgressBar::new(done).show_percentage());
                    view::muted(ui, if p.flag("scanning") { "Sucht nach Dateien …" } else { "Läuft …" });
                    if ui.button("Abbrechen").clicked() {
                        cx.call(refreshed(Call::delete(format!("futo-backups/jobs/{}", job.text("id")))));
                    }
                }
                None => {
                    if theme::primary_button(ui, "Jetzt sichern").clicked() {
                        let call = Call::post(format!("futo-backups/repository/{id}"), Value::Null);
                        cx.call(refreshed(call).say("Sicherung gestartet."));
                    }
                }
            }
            if let Some(job) =
                jobs.iter().find(|j| matches!(j.text("status"), "failed" | "warn" | "incomplete"))
            {
                for error in job["outcome"].list("errors").iter().filter_map(Value::as_str).take(3) {
                    ui.colored_label(theme::of(ui).danger, error);
                }
            }
        });
        let schedule = &status["schedule"];
        if schedule.is_object() {
            card(ui, "Zeitplan", |ui| {
                let path = format!("futo-backups/schedule/{}", schedule.text("id"));
                let mut on = !schedule.flag("paused");
                if view::switch(ui, &mut on, "Automatisch sichern", "") {
                    cx.call(refreshed(Call::patch(path.clone(), json!({ "paused": !on }))));
                }
                let now = schedule.text("cron").to_owned();
                let mut cron = now.clone();
                let mut options = vec![
                    ("@daily".to_owned(), "Jeden Tag"),
                    ("@weekly".to_owned(), "Jede Woche"),
                    ("@monthly".to_owned(), "Jeden Monat"),
                ];
                if !options.iter().any(|o| o.0 == now) {
                    options.push((now.clone(), &now));
                }
                if view::choice(ui, "zeitplan", &mut cron, &options) {
                    cx.call(refreshed(Call::patch(path, json!({ "cron": cron }))));
                }
            });
        }
        card(ui, "Gesicherte Stände", |ui| {
            let path = format!("futo-backups/repository/{id}/snapshots");
            let Some(list) = cx.store.live(&path, Duration::from_secs(30)) else {
                return view::muted(ui, cx.store.error(&path).unwrap_or("Lädt …"));
            };
            let mut list: Vec<&Value> = list.list("snapshots").iter().collect();
            list.sort_by(|a, b| b.text("time").cmp(a.text("time")));
            if list.is_empty() {
                view::muted(ui, "Noch keine.");
            }
            for s in list.iter().take(30) {
                ui.horizontal(|ui| {
                    ui.label(dates::short(s.text("time")));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        view::muted(ui, theme::bytes(s["summary"].number("totalBytes")));
                    });
                });
            }
        });
        card(ui, "Wiederherstellungs-Schlüssel", |ui| {
            if self.show_key {
                if let Some(key) = self.load_key(ui, cx) {
                    ui.label(RichText::new(grouped(&key)).monospace().size(17.0));
                }
                if ui.button("Ausblenden").clicked() {
                    (self.show_key, self.key) = (false, None);
                }
            } else if ui.button("Schlüssel anzeigen").clicked() {
                (self.show_key, self.key) = (true, None);
            }
        });
    }
}

/// Alles steht bereit: erste Sicherung mit denselben Vorgaben wie im Web anlegen.
fn first(ui: &mut Ui, cx: &mut Cx) {
    const STATE: &str = "futo-backups/integrations";
    card(ui, "Erste Sicherung", |ui| {
        let Some(state) = cx.store.get(STATE) else {
            return view::muted(ui, cx.store.error(STATE).unwrap_or("Lädt …"));
        };
        let state = &state["immichState"];
        if !state.is_object() {
            ui.label("Der Sicherungsdienst findet die Immich-Dateien nicht.");
            return;
        }
        ui.label("Gesichert werden alle Fotos, die Datenbank, die Einstellungen und alle externen Bibliotheken, einmal am Tag.");
        ui.add_space(8.0);
        if theme::primary_button(ui, "Sicherung anlegen und starten").clicked() {
            let body = json!({
                "name": "Immich", "worm": false, "cron": "@daily", "dataFolders": state["dataFolders"],
                "backupConfiguration": true, "libraries": ["all"],
            });
            let call = refreshed(Call::post("futo-backups/integrations/immich", body));
            cx.call(call.then(|app, made| {
                let start =
                    Call::post(format!("futo-backups/repository/{}", made.text("repositoryId")), Value::Null);
                app.store.call(refreshed(start).say("Sicherung gestartet."));
            }));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_compare_without_spaces() {
        let key = "abcd1234efgh5678ijkl";
        assert_eq!(grouped(key), "ABCD 1234 EFGH 5678\nIJKL");
        assert!(same_key(&grouped(key), key));
        assert!(!same_key("", ""));
        assert!(!same_key("abcd", key));
    }
}
