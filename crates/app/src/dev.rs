//! Nur zum Testen (`--features devtools`): spielt Eingaben ab, misst Zeiten, macht Bildschirmfotos.
//!
//! `IMMICH_MAC_SCRIPT="wait 2; shot a.png; scroll -40 600; key Right; click 300 300; quit"`

use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use eframe::egui::{
    Context, Event, Key, Modifiers, MouseWheelUnit, PointerButton, RawInput, TouchPhase, ViewportCommand,
    pos2, vec2,
};

use crate::images::Images;

static START: OnceLock<Instant> = OnceLock::new();

pub fn mark_start() {
    START.get_or_init(Instant::now);
}

#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl eframe::egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[derive(Default)]
pub struct Script {
    steps: VecDeque<String>,
    wait: Option<Instant>,
    scroll: Option<(f32, u32)>,
    shown: bool,
    began: Option<Instant>,
    last: Option<Instant>,
    /// (Abstand zum letzten Frame, Rechenzeit ui, Rechenzeit gesamt) in ms
    frames: Vec<[f32; 3]>,
    frame_no: u32,
    /// Nächste Seite, die geöffnet werden soll.
    pub page: Option<String>,
}

impl Script {
    pub fn from_env() -> Self {
        let text = std::env::var("IMMICH_MAC_SCRIPT").unwrap_or_default();
        let steps = text.split(';').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
        Self { steps, ..Self::default() }
    }

    pub fn frame_start(&mut self, _ctx: &Context, frame: &eframe::Frame) {
        let now = Instant::now();
        self.frame_no += 1;
        if self.scroll.is_some()
            && let Some(last) = self.last
        {
            let total = frame.info().cpu_usage.unwrap_or(0.0) * 1000.0;
            self.frames.push([(now - last).as_secs_f32() * 1000.0, 0.0, total]);
        }
        self.last = Some(now);
        self.began = Some(now);
    }

    pub fn frame_end(&mut self, ctx: &Context, images: &Images) {
        if let (Some(began), Some(f)) = (self.began, self.frames.last_mut()) {
            f[1] = began.elapsed().as_secs_f32() * 1000.0;
        }
        if !self.shown && images.shown() > 0 {
            self.shown = true;
            let ms = START.get().map_or(0, |s| s.elapsed().as_millis());
            println!("START erstes Bild nach {ms} ms (Frame {}, {} Bilder)", self.frame_no, images.shown());
        }
        if !self.steps.is_empty() || self.scroll.is_some() || self.wait.is_some() {
            ctx.request_repaint();
        }
    }

    fn report(&mut self) {
        let mut line = format!("SCROLL {} Frames", self.frames.len());
        for (i, name) in ["Abstand", "ui", "gesamt"].into_iter().enumerate() {
            let mut v: Vec<f32> = self.frames.iter().map(|f| f[i]).collect();
            v.sort_by(f32::total_cmp);
            let p = |q: f32| v.get(((v.len() - 1) as f32 * q) as usize).copied().unwrap_or(0.0);
            line += &format!(
                " | {name} ms p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}",
                p(0.5),
                p(0.95),
                p(0.99),
                p(1.0)
            );
        }
        println!("{line}");
        self.frames.clear();
    }

    pub fn inject(&mut self, ctx: &Context, input: &mut RawInput) {
        if let Some((dy, left)) = self.scroll {
            input.events.push(Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0.0, dy),
                phase: TouchPhase::Move,
                modifiers: Modifiers::NONE,
                source: eframe::egui::MouseWheelSource::Trackpad,
            });
            self.scroll = (left > 1).then_some((dy, left - 1));
            if self.scroll.is_none() {
                self.report();
            }
            return;
        }
        if let Some(until) = self.wait {
            if Instant::now() < until {
                return;
            }
            self.wait = None;
        }
        let Some(step) = self.steps.pop_front() else { return };
        let p: Vec<&str> = step.split_whitespace().collect();
        let n = |i: usize| p.get(i).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
        match p[0] {
            "wait" => self.wait = Some(Instant::now() + Duration::from_secs_f32(n(1))),
            "scroll" => self.scroll = Some((n(1), n(2) as u32)),
            "move" => input.events.push(Event::PointerMoved(pos2(n(1), n(2)))),
            "pinch" => input.events.push(Event::Zoom(n(1))),
            "text" => input.events.push(Event::Text(p[1].to_owned())),
            "click" => {
                let pos = pos2(n(1), n(2));
                input.events.push(Event::PointerMoved(pos));
                for pressed in [true, false] {
                    input.events.push(Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
            "key" => {
                if let Some(key) = Key::from_name(p[1]) {
                    input.events.push(Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    });
                }
            }
            "shot" => {
                let path = p[1].to_owned();
                ctx.request_screenshot(move |image| {
                    let [w, h] = image.resolution();
                    let data: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
                    if let Err(e) =
                        image::save_buffer(&path, &data, w as u32, h as u32, image::ColorType::Rgba8)
                    {
                        eprintln!("{path}: {e}");
                    }
                });
                self.wait = Some(Instant::now() + Duration::from_millis(300));
            }
            "page" => self.page = Some(p[1].to_owned()),
            "drop" => input.dropped_files.push(std::sync::Arc::new(Dropped(p[1].into()))),
            "quit" => ctx.send_viewport_cmd(ViewportCommand::Close),
            other => eprintln!("Unbekannter Schritt: {other}"),
        }
    }
}
