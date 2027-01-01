//! Natives Menü in der Menüleiste.

use std::str::FromStr;
use std::sync::Arc;

use muda::accelerator::Accelerator;
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

use crate::backend::{Backend, Msg};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Reload,
    Logout,
    Bigger,
    Smaller,
    Info,
    Fullscreen,
    Photos,
    People,
    Places,
    Albums,
    Upload,
    Licenses,
}

const ALL: [(Command, &str, &str, Option<&str>); 12] = [
    (Command::Reload, "reload", "Aktualisieren", Some("Cmd+KeyR")),
    (Command::Logout, "logout", "Abmelden …", None),
    (Command::Bigger, "bigger", "Größere Vorschaubilder", Some("Cmd+Equal")),
    (Command::Smaller, "smaller", "Kleinere Vorschaubilder", Some("Cmd+Minus")),
    (Command::Info, "info", "Informationen", Some("Cmd+KeyI")),
    (Command::Fullscreen, "fullscreen", "Vollbild", Some("Ctrl+Cmd+KeyF")),
    (Command::Photos, "photos", "Fotos", Some("Cmd+Digit1")),
    (Command::People, "people", "Personen", Some("Cmd+Digit2")),
    (Command::Places, "places", "Karte", Some("Cmd+Digit3")),
    (Command::Albums, "albums", "Alben", Some("Cmd+Digit4")),
    (Command::Upload, "upload", "Hochladen …", Some("Cmd+KeyU")),
    (Command::Licenses, "licenses", "Lizenzen", None),
];

fn item(command: Command) -> MenuItem {
    let (_, id, text, key) =
        ALL.iter().find(|(c, ..)| *c == command).expect("jeder Befehl steht in der Liste");
    MenuItem::with_id(*id, text, true, key.and_then(|k| Accelerator::from_str(k).ok()))
}

/// Baut das Menü auf. Der Rückgabewert muss am Leben bleiben.
pub fn install(backend: &Arc<Backend>) -> muda::Result<Menu> {
    let line = PredefinedMenuItem::separator;
    let app = Submenu::with_items(
        "Fotofenster",
        true,
        &[
            &PredefinedMenuItem::about(Some("Über Fotofenster"), None),
            &item(Command::Licenses),
            &line(),
            &item(Command::Logout),
            &line(),
            &PredefinedMenuItem::hide(Some("Fotofenster ausblenden")),
            &PredefinedMenuItem::hide_others(Some("Andere ausblenden")),
            &line(),
            &PredefinedMenuItem::quit(Some("Fotofenster beenden")),
        ],
    )?;
    let file = Submenu::with_items("Datei", true, &[&item(Command::Upload)])?;
    let view = Submenu::with_items(
        "Darstellung",
        true,
        &[
            &item(Command::Photos),
            &item(Command::People),
            &item(Command::Places),
            &item(Command::Albums),
            &line(),
            &item(Command::Reload),
            &line(),
            &item(Command::Bigger),
            &item(Command::Smaller),
            &line(),
            &item(Command::Info),
            &item(Command::Fullscreen),
        ],
    )?;
    let window = Submenu::with_items(
        "Fenster",
        true,
        &[
            &PredefinedMenuItem::minimize(Some("Im Dock ablegen")),
            &PredefinedMenuItem::close_window(Some("Schließen")),
        ],
    )?;
    let menu = Menu::with_items(&[&app, &file, &view, &window])?;
    menu.init_for_nsapp();
    let backend = backend.clone();
    let handler = move |event: MenuEvent| {
        if let Some((command, ..)) = ALL.iter().find(|(_, id, ..)| event.id() == *id) {
            backend.send(Msg::Menu(*command));
        }
    };
    MenuEvent::set_event_handler(Some(Arc::new(handler)));
    Ok(menu)
}
