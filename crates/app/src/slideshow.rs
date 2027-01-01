//! Einstellungen der Diashow.

use eframe::egui::{DragValue, Ui};

use crate::config::{Order, Slideshow};
use crate::view::{Cx, View, buttons, choice, switch, title};

pub struct Options(pub Slideshow);

impl View for Options {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let s = &mut self.0;
        title(ui, "Diashow");
        ui.horizontal(|ui| {
            ui.label("Sekunden pro Foto");
            ui.add(DragValue::new(&mut s.seconds).range(1..=600));
        });
        ui.horizontal(|ui| {
            ui.label("Reihenfolge");
            let orders =
                [(Order::Forward, "Vorwärts"), (Order::Backward, "Rückwärts"), (Order::Shuffle, "Zufällig")];
            choice(ui, "diashow-folge", &mut s.order, &orders);
        });
        ui.add_space(6.0);
        switch(ui, &mut s.fill, "Bildschirm füllen", "Ränder werden dabei abgeschnitten.");
        switch(ui, &mut s.fade, "Bilder überblenden", "");
        switch(ui, &mut s.progress, "Fortschritt zeigen", "");
        switch(ui, &mut s.repeat, "Am Ende von vorn beginnen", "");
        if buttons(ui, cx, "Sichern", true) {
            let options = self.0.clone();
            cx.run(move |app| {
                app.config.slideshow = options;
                app.config.save();
            });
            cx.close();
        }
    }
}
