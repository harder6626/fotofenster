//! Personen: Übersicht, benennen, zusammenführen, ausblenden, Gesichter zuordnen.

use eframe::egui::{
    Align2, Button, Color32, Context, CornerRadius, CursorIcon, FontId, Id, Image, Key as Kbd, Rect,
    RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2, pos2, vec2,
};
use immich_api::types::{Person, PersonChange};
use uuid::Uuid;

use crate::dates;
use crate::images::{Images, Key};

const TILE: Vec2 = vec2(140.0, 172.0);
const PORTRAIT: f32 = 116.0;
const RED: Color32 = Color32::from_rgb(215, 70, 60);

/// Änderung, die an den Server geht.
#[derive(Debug, Clone)]
pub enum Edit {
    Change { id: Uuid, change: PersonChange },
    Merge { keep: Uuid, others: Vec<Uuid> },
    Assign { face: Uuid, to: Target },
}

#[derive(Debug, Clone)]
pub enum Target {
    Existing(Uuid),
    New(String),
}

pub fn name_of(person: &Person) -> Option<&str> {
    person.name.as_deref().filter(|n| !n.is_empty())
}

/// Rundes Porträt einer Person.
pub fn portrait(ui: &Ui, images: &mut Images, person: &Person, rect: Rect) {
    let round = CornerRadius::same((rect.width() / 2.0) as u8);
    match images.get(Key::face(person)) {
        Some(t) => Image::new((t, rect.size())).corner_radius(round).paint_at(ui, rect),
        None => {
            ui.painter().rect_filled(rect, round, ui.visuals().faint_bg_color);
        }
    }
}

pub enum Action {
    Open(Uuid),
    Dialog(Box<Dialog>),
}

#[derive(Default)]
pub struct PeopleView {
    search: String,
    show_hidden: bool,
    selected: Vec<Uuid>,
}

impl PeopleView {
    pub fn show(&mut self, ui: &mut Ui, images: &mut Images, people: Option<&[Person]>) -> Option<Action> {
        let Some(people) = people else {
            ui.centered_and_justified(|ui| ui.label("Lädt …"));
            return None;
        };
        let mut action = None;
        self.selected.retain(|id| people.iter().any(|p| p.id == *id));
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.search).hint_text("Person suchen").desired_width(220.0));
            ui.checkbox(&mut self.show_hidden, "Ausgeblendete zeigen");
            if self.selected.len() >= 2 {
                let text = format!("{} Personen zusammenführen …", self.selected.len());
                if ui.button(text).clicked() {
                    action = Some(Action::Dialog(Box::new(Dialog::merge(&self.selected, people))));
                }
            }
            if self.selected.is_empty() {
                ui.label(RichText::new("Zum Zusammenführen mehrere mit Cmd-Klick auswählen").weak());
            } else if ui.button("Auswahl aufheben").clicked() {
                self.selected.clear();
            }
        });
        ui.add_space(8.0);
        let search = self.search.trim().to_lowercase();
        let list: Vec<&Person> = people
            .iter()
            .filter(|p| self.show_hidden || !p.is_hidden)
            .filter(|p| search.is_empty() || name_of(p).is_some_and(|n| n.to_lowercase().contains(&search)))
            .collect();
        if list.is_empty() {
            ui.label("Keine Personen gefunden.");
            return action;
        }
        let columns = ((ui.available_width() / TILE.x) as usize).max(1);
        ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            TILE.y,
            list.len().div_ceil(columns),
            |ui, rows| {
                for row in rows {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for person in list.iter().skip(row * columns).take(columns) {
                            if let Some(a) = self.tile(ui, images, person) {
                                action = Some(a);
                            }
                        }
                    });
                }
            },
        );
        action
    }

    fn tile(&mut self, ui: &mut Ui, images: &mut Images, person: &Person) -> Option<Action> {
        let (rect, _) = ui.allocate_exact_size(TILE, Sense::hover());
        let face = Rect::from_center_size(
            pos2(rect.center().x, rect.top() + PORTRAIT / 2.0 + 6.0),
            Vec2::splat(PORTRAIT),
        );
        let id = Id::unique(("person", person.id));
        let photo = ui.interact(face, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        portrait(ui, images, person, face);
        let painter = ui.painter();
        if person.is_hidden {
            painter.circle_filled(face.center(), PORTRAIT / 2.0, Color32::from_black_alpha(150));
            let font = FontId::proportional(12.0);
            painter.text(face.center(), Align2::CENTER_CENTER, "ausgeblendet", font, Color32::WHITE);
        }
        let accent = ui.visuals().selection.bg_fill;
        if self.selected.contains(&person.id) {
            painter.circle_stroke(face.center(), PORTRAIT / 2.0 + 2.0, Stroke::new(4.0, accent));
        } else if photo.hovered() {
            painter.circle_stroke(face.center(), PORTRAIT / 2.0 + 1.0, Stroke::new(2.0, accent));
        }
        let label =
            Rect::from_min_max(pos2(rect.left() + 4.0, face.bottom() + 6.0), rect.max - vec2(4.0, 8.0));
        let text = match name_of(person) {
            Some(name) => RichText::new(name).size(14.0),
            None => RichText::new("Name hinzufügen").size(13.0).weak(),
        };
        let name = ui.put(label, Button::new(text).frame(false).truncate()).on_hover_text("Bearbeiten");
        if name.clicked() {
            return Some(Action::Dialog(Box::new(Dialog::person(person))));
        }
        if photo.clicked() {
            if ui.input(|i| i.modifiers.command) {
                match self.selected.iter().position(|id| *id == person.id) {
                    Some(i) => drop(self.selected.remove(i)),
                    None => self.selected.push(person.id),
                }
                return None;
            }
            return Some(Action::Open(person.id));
        }
        None
    }
}

enum Subject {
    /// Person bearbeiten.
    Person(Person),
    /// Ein Gesicht auf einem Foto zuordnen.
    Face(Uuid),
    /// Mehrere ausgewählte Personen zusammenführen.
    Merge { keep: Person, others: Vec<Uuid> },
}

pub enum Outcome {
    Close,
    Do(Edit),
}

/// Fenster zum Benennen und Zuordnen.
pub struct Dialog {
    subject: Subject,
    name: String,
    birth: String,
    hidden: bool,
    /// Gefundene gleiche Person: erst nachfragen, dann zusammenführen.
    same: Option<Person>,
    fresh: bool,
}

impl Dialog {
    fn new(subject: Subject) -> Self {
        Self { subject, name: String::new(), birth: String::new(), hidden: false, same: None, fresh: true }
    }

    pub fn person(person: &Person) -> Self {
        Self {
            name: name_of(person).unwrap_or_default().to_owned(),
            birth: person.birth_date.as_deref().and_then(dates::german_date).unwrap_or_default(),
            hidden: person.is_hidden,
            ..Self::new(Subject::Person(person.clone()))
        }
    }

    pub fn face(face: Uuid) -> Self {
        Self::new(Subject::Face(face))
    }

    /// Die erste benannte Person bleibt bestehen.
    fn merge(ids: &[Uuid], people: &[Person]) -> Self {
        let mut chosen: Vec<&Person> =
            ids.iter().filter_map(|id| people.iter().find(|p| p.id == *id)).collect();
        chosen.sort_by_key(|p| name_of(p).is_none());
        let others = chosen[1..].iter().map(|p| p.id).collect();
        Self::new(Subject::Merge { keep: chosen[0].clone(), others })
    }

    pub fn show(&mut self, ctx: &Context, images: &mut Images, people: &[Person]) -> Option<Outcome> {
        let response = crate::theme::modal(ctx, Id::unique("person-dialog")).show(ctx, |ui| {
            ui.set_width(380.0);
            match &self.subject {
                Subject::Merge { keep, others } => confirm_many(ui, images, keep, others),
                Subject::Person(person) if self.same.is_some() => {
                    let person = person.clone();
                    self.confirm_same(ui, images, &person)
                }
                Subject::Person(person) => {
                    let person = person.clone();
                    self.edit_person(ui, images, &person, people)
                }
                Subject::Face(face) => {
                    let face = *face;
                    self.pick_person(ui, images, face, people)
                }
            }
        });
        let close = response.should_close();
        response.inner.or(close.then_some(Outcome::Close))
    }

    fn name_field(&mut self, ui: &mut Ui) -> bool {
        let field = ui.add(
            TextEdit::singleline(&mut self.name)
                .hint_text("Name")
                .desired_width(f32::INFINITY)
                .margin(vec2(8.0, 6.0)),
        );
        if std::mem::take(&mut self.fresh) {
            field.request_focus();
        }
        field.lost_focus() && ui.input(|i| i.key_pressed(Kbd::Enter))
    }

    fn edit_person(
        &mut self,
        ui: &mut Ui,
        images: &mut Images,
        person: &Person,
        people: &[Person],
    ) -> Option<Outcome> {
        title(ui, "Person bearbeiten");
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(72.0), Sense::hover());
            portrait(ui, images, person, rect);
            ui.label("Gib einen Namen ein. Gibt es die Person schon,\nwähle sie unten aus.");
        });
        ui.add_space(8.0);
        let enter = self.name_field(ui);
        let typed = self.name.trim().to_owned();
        let renamed = typed != name_of(person).unwrap_or_default();
        if renamed && !typed.is_empty() {
            self.same = suggestions(ui, images, people, &typed, Some(person.id));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label("Geburtstag");
            ui.add(TextEdit::singleline(&mut self.birth).hint_text("TT.MM.JJJJ").desired_width(110.0));
        });
        let birth = match self.birth.trim() {
            "" => Some(String::new()),
            text => dates::iso_date(text),
        };
        if birth.is_none() {
            ui.colored_label(RED, "Bitte so schreiben: 31.12.2001");
        }
        ui.checkbox(&mut self.hidden, "Person ausblenden");
        ui.add_space(12.0);
        let mut outcome = None;
        ui.horizontal(|ui| {
            let save = ui.add_enabled(birth.is_some(), Button::new("Sichern")).clicked();
            if let (true, Some(birth)) = (save || enter, birth) {
                let twin = people.iter().find(|p| p.id != person.id && same_name(p, &typed));
                match twin.filter(|_| renamed) {
                    Some(twin) => self.same = Some(twin.clone()),
                    None => outcome = Some(self.change(person, birth)),
                }
            }
            if ui.button("Abbrechen").clicked() {
                outcome = Some(Outcome::Close);
            }
        });
        outcome
    }

    /// Schickt nur, was sich wirklich geändert hat.
    fn change(&self, person: &Person, birth: String) -> Outcome {
        let name = self.name.trim().to_owned();
        let change = PersonChange {
            name: (name != name_of(person).unwrap_or_default()).then_some(name),
            birth_date: (birth != person.birth_date.as_deref().unwrap_or_default()).then_some(birth),
            hidden: (self.hidden != person.is_hidden).then_some(self.hidden),
        };
        if change.name.is_none() && change.birth_date.is_none() && change.hidden.is_none() {
            return Outcome::Close;
        }
        Outcome::Do(Edit::Change { id: person.id, change })
    }

    fn confirm_same(&mut self, ui: &mut Ui, images: &mut Images, person: &Person) -> Option<Outcome> {
        let same = self.same.clone()?;
        let name = name_of(&same).unwrap_or("Unbenannt").to_owned();
        title(ui, "Ist das dieselbe Person?");
        faces_row(ui, images, &[person, &same]);
        ui.label(format!("„{name}“ gibt es schon. Beim Zusammenführen kommen alle Fotos zu einer Person."));
        ui.label(RichText::new("Das lässt sich nicht rückgängig machen.").color(RED));
        ui.add_space(12.0);
        let mut outcome = None;
        ui.horizontal(|ui| {
            if ui.button("Ja, zusammenführen").clicked() {
                outcome = Some(Outcome::Do(Edit::Merge { keep: same.id, others: vec![person.id] }));
            }
            if ui.button("Nein, heißt nur gleich").clicked() {
                self.name = name;
                let birth = dates::iso_date(self.birth.trim()).unwrap_or_default();
                outcome = Some(self.change(person, birth));
            }
            if ui.button("Zurück").clicked() {
                self.same = None;
            }
        });
        outcome
    }

    fn pick_person(
        &mut self,
        ui: &mut Ui,
        images: &mut Images,
        face: Uuid,
        people: &[Person],
    ) -> Option<Outcome> {
        title(ui, "Wer ist das?");
        ui.label("Wähle eine Person oder gib einen neuen Namen ein. Das gilt nur für dieses Foto.");
        ui.add_space(8.0);
        let enter = self.name_field(ui);
        let typed = self.name.trim().to_owned();
        let assign = |to| Some(Outcome::Do(Edit::Assign { face, to }));
        if let Some(person) = suggestions(ui, images, people, &typed, None) {
            return assign(Target::Existing(person.id));
        }
        ui.add_space(12.0);
        let known = people.iter().find(|p| same_name(p, &typed));
        let mut outcome = None;
        ui.horizontal(|ui| {
            let text = match known {
                _ if typed.is_empty() => "Neue Person anlegen".to_owned(),
                Some(_) => format!("„{typed}“ zuordnen"),
                None => format!("Neue Person „{typed}“ anlegen"),
            };
            let go = ui.add_enabled(!typed.is_empty(), Button::new(text)).clicked();
            if (go || enter) && !typed.is_empty() {
                outcome =
                    assign(known.map_or_else(|| Target::New(typed.clone()), |p| Target::Existing(p.id)));
            }
            if ui.button("Abbrechen").clicked() {
                outcome = Some(Outcome::Close);
            }
        });
        outcome
    }
}

fn confirm_many(ui: &mut Ui, images: &mut Images, keep: &Person, others: &[Uuid]) -> Option<Outcome> {
    title(ui, "Personen zusammenführen?");
    faces_row(ui, images, &[keep]);
    let name = name_of(keep).unwrap_or("diese unbenannte Person");
    ui.label(format!("Alle Fotos der {} ausgewählten Personen gehören danach zu: {name}", others.len() + 1));
    ui.label(RichText::new("Das lässt sich nicht rückgängig machen.").color(RED));
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.button("Zusammenführen").clicked() {
            return Some(Outcome::Do(Edit::Merge { keep: keep.id, others: others.to_vec() }));
        }
        ui.button("Abbrechen").clicked().then_some(Outcome::Close)
    })
    .inner
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(18.0).strong());
    ui.add_space(8.0);
}

fn faces_row(ui: &mut Ui, images: &mut Images, people: &[&Person]) {
    ui.horizontal(|ui| {
        for person in people {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(88.0), Sense::hover());
            portrait(ui, images, person, rect);
        }
    });
    ui.add_space(8.0);
}

fn same_name(person: &Person, name: &str) -> bool {
    !name.is_empty() && name_of(person).is_some_and(|n| n.trim().to_lowercase() == name.to_lowercase())
}

/// Bekannte Personen passend zur Eingabe. Gibt die angeklickte zurück.
fn suggestions(
    ui: &mut Ui,
    images: &mut Images,
    people: &[Person],
    typed: &str,
    except: Option<Uuid>,
) -> Option<Person> {
    let typed = typed.to_lowercase();
    let mut chosen = None;
    ui.add_space(4.0);
    ScrollArea::vertical().max_height(210.0).show(ui, |ui| {
        let hits = people.iter().filter(|p| {
            Some(p.id) != except && name_of(p).is_some_and(|n| n.to_lowercase().contains(&typed))
        });
        for person in hits.take(40) {
            let size = vec2(ui.available_width(), 40.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            if !ui.is_rect_visible(rect) {
                continue;
            }
            if response.hovered() {
                ui.painter().rect_filled(rect, 6.0, ui.visuals().widgets.hovered.weak_bg_fill);
            }
            let face = Rect::from_min_size(rect.min + vec2(4.0, 4.0), Vec2::splat(32.0));
            portrait(ui, images, person, face);
            let pos = pos2(face.right() + 10.0, rect.center().y);
            let (font, color) = (FontId::proportional(14.0), ui.visuals().text_color());
            ui.painter().text(pos, Align2::LEFT_CENTER, name_of(person).unwrap_or_default(), font, color);
            if response.clicked() {
                chosen = Some(person.clone());
            }
        }
    });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(n: u128, name: Option<&str>) -> Person {
        Person {
            id: Uuid::from_u128(n),
            name: name.map(str::to_owned),
            birth_date: None,
            is_hidden: false,
            updated_at: None,
        }
    }

    #[test]
    fn merge_keeps_the_named_person() {
        let people = [person(1, None), person(2, Some("Anna")), person(3, None)];
        let d = Dialog::merge(&[people[0].id, people[1].id, people[2].id], &people);
        let Subject::Merge { keep, others } = d.subject else { panic!() };
        assert_eq!(keep.id, people[1].id);
        assert_eq!(others, [people[0].id, people[2].id]);
    }

    #[test]
    fn only_changes_are_sent() {
        let p = person(1, Some("Anna"));
        let mut d = Dialog::person(&p);
        assert!(matches!(d.change(&p, String::new()), Outcome::Close));
        d.name = " Anna B. ".into();
        let Outcome::Do(Edit::Change { change, .. }) = d.change(&p, String::new()) else { panic!() };
        assert_eq!(change.name.as_deref(), Some("Anna B."));
        assert!(change.birth_date.is_none() && change.hidden.is_none());
    }
}
