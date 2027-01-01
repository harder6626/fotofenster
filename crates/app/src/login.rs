//! Anmelde-Ansicht.

use eframe::egui::{Align, Button, Color32, Key, Layout, RichText, TextEdit, Ui, vec2};

use crate::config::Config;

#[derive(Default)]
pub struct Login {
    server: String,
    email: String,
    /// Passwort oder API-Schlüssel; wird beim Absenden geleert.
    secret: String,
    api_key: bool,
    pub busy: bool,
    pub message: Option<String>,
}

impl Login {
    pub fn new(config: &Config, message: Option<String>) -> Self {
        Self {
            server: config.server.clone(),
            email: config.account.clone(),
            api_key: config.api_key_login,
            message,
            ..Self::default()
        }
    }

    /// Gibt Einstellungen und Geheimnis zurück, wenn "Anmelden" gedrückt wurde.
    pub fn show(&mut self, ui: &mut Ui, config: &Config) -> Option<(Config, String)> {
        let mut submit = false;
        ui.with_layout(Layout::top_down(Align::Center), |ui| {
            ui.add_space((ui.available_height() * 0.5 - 210.0).max(20.0));
            ui.set_max_width(340.0);
            ui.label(RichText::new("Fotofenster für Immich").size(30.0).strong());
            ui.add_space(4.0);
            ui.label("Mit deinem Immich-Server verbinden");
            ui.add_space(20.0);
            ui.add_enabled_ui(!self.busy, |ui| {
                field(ui, "Server", &mut self.server, "https://immich.beispiel.de", false);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.selectable_label(!self.api_key, "E-Mail und Passwort").clicked() {
                        self.api_key = false;
                    }
                    if ui.selectable_label(self.api_key, "API-Schlüssel").clicked() {
                        self.api_key = true;
                    }
                });
                ui.add_space(8.0);
                if !self.api_key {
                    field(ui, "E-Mail", &mut self.email, "", false);
                }
                let label = if self.api_key { "API-Schlüssel" } else { "Passwort" };
                field(ui, label, &mut self.secret, "", true);
                ui.add_space(14.0);
                let ready = !self.server.trim().is_empty()
                    && !self.secret.is_empty()
                    && (self.api_key || !self.email.trim().is_empty());
                let text = if self.busy { "Verbinde …" } else { "Anmelden" };
                let button = ui.add_enabled(ready, Button::new(text).min_size(vec2(340.0, 34.0)));
                submit = button.clicked() || (ready && ui.input(|i| i.key_pressed(Key::Enter)));
            });
            ui.add_space(12.0);
            if let Some(message) = &self.message {
                ui.colored_label(Color32::from_rgb(215, 70, 60), message);
            }
            ui.add_space(8.0);
            ui.label(RichText::new("Der Zugang wird nur im macOS-Schlüsselbund gespeichert.").small().weak());
        });
        if !submit {
            return None;
        }
        self.busy = true;
        self.message = None;
        let config = Config {
            server: address(&self.server),
            account: self.email.trim().to_owned(),
            api_key_login: self.api_key,
            ..config.clone()
        };
        Some((config, std::mem::take(&mut self.secret)))
    }
}

/// Ohne Angabe gilt https, damit das Passwort nie unverschlüsselt losgeht.
fn address(text: &str) -> String {
    let text = text.trim().trim_end_matches('/');
    if text.contains("://") { text.to_owned() } else { format!("https://{text}") }
}

fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, password: bool) {
    ui.with_layout(Layout::top_down(Align::Min), |ui| {
        ui.label(RichText::new(label).small());
        ui.add(
            TextEdit::singleline(value)
                .id_salt(label)
                .hint_text(hint)
                .password(password)
                .desired_width(f32::INFINITY)
                .margin(vec2(8.0, 6.0)),
        );
    });
    ui.add_space(4.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_empty_and_completes_the_address() {
        assert!(Login::new(&Config::default(), None).server.is_empty());
        assert_eq!(address(" immich.beispiel.de/ "), "https://immich.beispiel.de");
        assert_eq!(address("http://192.168.1.5:2283"), "http://192.168.1.5:2283");
    }
}
