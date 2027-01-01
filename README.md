<p align="center">
  <img src="docs/bilder/titel.jpg" alt="Fotofenster im hellen und dunklen Modus">
</p>

<h1 align="center">Fotofenster für Immich</h1>

<p align="center">
  Deine Fotos vom eigenen <a href="https://immich.app">Immich</a>-Server, als richtige Mac-App.<br>
  Komplett in Rust geschrieben, ohne eingebauten Browser.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/macOS-13%2B-4250AF?logo=apple&logoColor=white" alt="macOS 13 oder neuer">
  <img src="https://img.shields.io/badge/Apple--Chip%20%2B%20Intel-18C249" alt="Apple-Chip und Intel">
  <img src="https://img.shields.io/badge/Rust-FA2921?logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/Immich-v4.0.1-FFB400" alt="Immich v4.0.1">
</p>

> Inoffizielles Projekt. Es gehört nicht zum Immich-Team und wird von ihm weder unterstützt noch geprüft. Alle Bilder hier zeigen gemalte Testfotos und erfundene Personen.

## Warum?
- ⚡ **Schnell:** Das erste Bild ist nach 0,1 bis 0,2 Sekunden da (MacBook Air M4, Test-Server mit 20.000 Fotos)
- 🖼️ **Vertraut:** Aufbau und Aussehen wie in der Web-Oberfläche, hell und dunkel
- 🔒 **Sicher:** Der Zugang liegt nur im macOS-Schlüsselbund
- 📁 **Praktisch:** Dateien ins Fenster ziehen oder einen Ordner von selbst hochladen lassen

## Einblicke
| Foto mit allen Infos | Karte |
|---|---|
| ![Foto mit Informationen](docs/bilder/foto.jpg) | ![Karte mit Fotos](docs/bilder/karte.jpg) |
| **Personen** | **Erkunden** |
| ![Personen](docs/bilder/personen.jpg) | ![Erkunden](docs/bilder/erkunden.jpg) |
| **Alben** | **Duplikate aufräumen** |
| ![Alben](docs/bilder/alben.jpg) | ![Duplikate](docs/bilder/duplikate.jpg) |

<details>
<summary><b>Zeitleiste in groß (hell und dunkel)</b></summary>

![Zeitleiste hell](docs/bilder/hell.jpg)
![Zeitleiste dunkel](docs/bilder/dunkel.jpg)
</details>

## Installieren
1. Passende Datei laden (Apple-Menü → „Über diesen Mac“ zeigt, was du hast):

   | Dein Mac | Download |
   |---|---|
   | Apple-Chip (M1 oder neuer) | [**Fotofenster-Apple-Chip.dmg**](https://github.com/harder6626/fotofenster/releases/latest/download/Fotofenster-Apple-Chip.dmg) |
   | Intel | [**Fotofenster-Intel.dmg**](https://github.com/harder6626/fotofenster/releases/latest/download/Fotofenster-Intel.dmg) |
2. Die Datei öffnen und „Fotofenster“ in „Programme“ ziehen.
3. Beim ersten Start die Server-Adresse eintippen und mit E-Mail und Passwort anmelden. Das ist besser als ein
   API-Schlüssel: Nur so erlaubt der Server den schnellen Abgleich.

**macOS blockiert die App?** Sie ist nicht bei Apple angemeldet. Systemeinstellungen → Datenschutz & Sicherheit →
„Dennoch öffnen“. Nach jeder neuen Version fragt macOS außerdem einmal nach dem Schlüsselbund: „Immer erlauben“.

**Getestet** nur mit macOS 27 auf einem Mac mit Apple-Chip. Die Intel-Version ist noch nie auf einem Intel-Mac gelaufen.

## Was die App kann
- Fotos, Erkunden, Karte, Geteiltes, Favoriten, Alben, Archiv, gesperrter Ordner, Papierkorb, Suche
- Auswählen und dann: zu Album, Favorit, herunterladen, archivieren, sperren, in den Papierkorb
- Hochladen mit Prüfung auf Duplikate. Ist ein Album offen, landen die Dateien auch dort
- Fotos ändern: Beschreibung, Datum, Ort, Sterne, Tags (Info-Leiste, I); drehen, spiegeln, zuschneiden
  (Bild-Stift oben rechts, das Original bleibt erhalten); stapeln (auswählen, dann ⋮)
- Teilen: Alben für andere, Kommentare und Likes, Links mit Passwort und Ablaufdatum
- Erinnerungen, Tags, Ordner-Ansicht, Diashow (Leertaste hält an, Esc beendet)
- Werkzeuge: Duplikate, Standorte, Workflows, große Dateien
- Konto: Name, Profilbild, Passwort, PIN, API-Schlüssel, Partner, Geräte, Funktionen ein- und ausschalten
- Verwaltung: Benutzer, externe Bibliotheken, alle Server-Einstellungen, Wartung, Server-Aufgaben, Sicherung

Änderungen gelten sofort auf dem Server. Der Papierkorb lässt sich zurückholen, „Endgültig löschen“ nicht.

Mit Absicht nicht dabei, weil ein Fehler den Server lahmlegen könnte: Datenbank oder Sicherung
wiederherstellen und der Wartungsmodus. Nur die Anmeldung bei FUTO Cloud (für die Sicherung) läuft auf
deren eigener Seite; den Code dafür zeigt die App.

Fehlt noch: andere Sprachen, Import aus Apples Fotos-Mediathek.

## Bedienung
| Taste | Wirkung |
|---|---|
| ← → oder Wischen | blättern |
| Esc | zurück zur Zeitleiste |
| Leertaste | Video anhalten / Live-Foto abspielen |
| Pinch, Doppelklick, + − | Foto zoomen |
| I oder ⌘I | Informationen |
| F oder ⌃⌘F | Vollbild |
| ⌘+ ⌘− oder Pinch in der Zeitleiste | Größe der Vorschaubilder |
| ⌘R | aktualisieren |
| ⌘1 ⌘2 ⌘3 ⌘4 | Fotos, Personen, Karte, Alben |
| ⌘U oder Dateien ins Fenster ziehen | hochladen |
| Haken am Foto, ⌘-Klick, ⇧-Klick, ⌘A | auswählen |
| ⌘↑ / ⌘↓ | neueste / älteste Fotos |

## Von selbst
Beides unter Kontoeinstellungen → App-Einstellungen, am Anfang aus:
- Bei der Anmeldung am Mac öffnen
- Neue Fotos aus einem Ordner hochladen: auch alles, was schon darin liegt, samt Unterordnern. Läuft nur,
  solange die App offen ist. Im Ordner wird nichts gelöscht. Was in Immich gelöscht wurde, kommt nicht wieder.

## Personen
- Auf den Namen klicken: benennen, Geburtstag, ausblenden. Auf das Gesicht klicken: alle Fotos zeigen.
- Gleiche Person doppelt? Den vorhandenen Namen wählen oder mehrere mit ⌘-Klick auswählen und
  zusammenführen. Das lässt sich nicht rückgängig machen.
- Falsch erkanntes Gesicht: Foto öffnen, Info (I), Gesicht anklicken, „Das ist jemand anderes …“.

## Wo liegt was?
- Zugang: macOS-Schlüsselbund, Eintrag „Fotofenster“
- Zwischenspeicher: `~/Library/Caches/Fotofenster` (5 GB Bilder, einstellbar; wird beim Abmelden geleert)
- Gesperrte Fotos werden nie auf dem Mac gespeichert, nur kurz im Arbeitsspeicher gehalten
- Einstellungen: `~/Library/Application Support/Fotofenster/config.json`

Die kleine Karte in den Informationen lädt Kartenteile von OpenStreetMap. Dabei erfährt deren
Server die ungefähre Gegend des Fotos.

## Aufbau
- `crates/api` – spricht mit dem Server
- `crates/cache` – Datenbank und Bilddateien auf dem Mac
- `crates/app` – Oberfläche
- `crates/mock` – erfundener Test-Server, gehört nicht zur App; vergleicht jede Anfrage mit `spec/`
- `spec/` – API-Beschreibung des Servers
- `scripts/` – baut App, ZIP und DMG, zeichnet das Logo (`scripts/logo/`) und sammelt die Lizenztexte

## Selbst bauen
[Rust](https://rustup.rs) installieren, dann:
```
cargo install cargo-bundle
scripts/app-bauen.sh         # Apple-Chip
scripts/app-bauen.sh intel   # Intel, braucht: rustup target add x86_64-apple-darwin
```
App, DMG und ZIP liegen danach in `fertig/` und `target/`.

## Prüfen
```
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```
Messen ohne echten Server: `cargo run --release -p immich-mock`, dazu die App mit
`--features devtools` (siehe `crates/app/src/dev.rs`).

## Lizenz
[AGPL-3.0](LICENSE): Du darfst die App nutzen, ändern und weitergeben. Wer sie weitergibt, auch geändert, muss den
Quelltext unter derselben Lizenz mitliefern. Es gibt keine Gewährleistung.

Die Texte der Server-Einstellungen und die API-Beschreibung stammen aus dem
[Immich-Projekt](https://github.com/immich-app/immich) (AGPL-3.0). „Immich“ ist eine Marke ihres Inhabers und steht hier
nur dafür, wozu die App passt. Außerdem enthalten: Google Sans (OFL 1.1), Material Design Icons (Apache 2.0) und viele
Rust-Bausteine. Alle Lizenztexte stehen in der App unter Fotofenster → Lizenzen. Karten: © OpenStreetMap-Mitwirkende.
