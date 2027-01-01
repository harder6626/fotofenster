//! Gemalte Landschaften und Gesichter als Testbilder. Alles berechnet, keine echten Fotos.

use image::{Rgb, RgbImage};

type Color = [f32; 3];

const fn hex(c: u32) -> Color {
    [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32]
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn rgb(c: Color) -> Rgb<u8> {
    Rgb(c.map(|v| v.clamp(0.0, 255.0) as u8))
}

/// Zufallszahl von 0 bis 1, immer gleich für gleiche Eingaben.
fn rand(a: i32, b: u32) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x9E37_79B9) ^ b.wrapping_mul(0x85EB_CA6B);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) & 0xFFFF) as f32 / 65535.0
}

fn noise(x: f32, seed: u32) -> f32 {
    let (i, f) = (x.floor() as i32, x - x.floor());
    let f = f * f * (3.0 - 2.0 * f);
    rand(i, seed) * (1.0 - f) + rand(i + 1, seed) * f
}

/// Gezackte Linie aus mehreren Größen übereinander.
fn rough(x: f32, seed: u32, octaves: u32) -> f32 {
    (0..octaves).map(|o| noise(x * 2f32.powi(o as i32), seed + o) * 0.5f32.powi(o as i32 + 1)).sum()
}

/// Himmel oben und unten, ferne und nahe Berge, Sonne.
struct Palette(Color, Color, Color, Color, Color);

const PALETTES: [Palette; 8] = [
    Palette(hex(0x3B4C86), hex(0xFBC08A), hex(0xB08BB0), hex(0x232448), hex(0xFFF0CF)),
    Palette(hex(0x3F86D2), hex(0xD5ECF8), hex(0x93B7CF), hex(0x2A5B3C), hex(0xFFFDEB)),
    Palette(hex(0x57307F), hex(0xFF8A63), hex(0xC05A74), hex(0x2B1838), hex(0xFFE3A8)),
    Palette(hex(0x0A1029), hex(0x35558A), hex(0x2F4D76), hex(0x080D1C), hex(0xF4F1DE)),
    Palette(hex(0x9CC4BE), hex(0xF3F5E4), hex(0xA3C4B6), hex(0x1D4337), hex(0xFFFFFF)),
    Palette(hex(0x6FA9CF), hex(0xFBE3BB), hex(0xE3B077), hex(0x8A4B25), hex(0xFFF6DA)),
    Palette(hex(0x6F9CCB), hex(0xF2F6FB), hex(0xBCD0E4), hex(0x4C7099), hex(0xFFFFFF)),
    Palette(hex(0x5AB6D6), hex(0xFFD9CB), hex(0xE59CA6), hex(0x31506E), hex(0xFFF3E0)),
];

pub fn landscape(i: usize, w: u32, h: u32) -> RgbImage {
    let (seed, kind) = (i as u32 * 97 + 11, i % 6);
    let Palette(top, low, far, near, sun) = PALETTES[(i * 5 + i / 6) % PALETTES.len()];
    let dark = top[2] < 60.0;
    let (wf, hf) = (w as f32, h as f32);
    let aspect = wf / hf;
    let soft = hf / 1.4;
    // Meer und See haben einen Horizont, alles andere reicht bis unten.
    let water = match kind {
        1 => 0.58,
        3 => 0.62,
        _ => 2.0,
    };
    let layers = match kind {
        1 => 1,
        3 => 3,
        5 => 2,
        _ => 5,
    };
    let ridge = |l: usize, x: f32| {
        let (d, s) = (l as f32 / 4.0, seed + l as u32 * 31);
        let x = x * aspect;
        match kind {
            0 => 0.44 + d * 0.42 - rough(x * (2.6 - d), s, 6) * (0.42 - d * 0.16),
            1 => water + 0.015 - (rough(x * 1.7, s, 5) - 0.42).max(0.0) * 0.5,
            2 => {
                let cell = (x * 34.0).floor();
                let inside = 1.0 - ((x * 34.0 - cell) * 2.0 - 1.0).abs();
                let tree = if l >= 3 { inside * (0.02 + rand(cell as i32, s) * 0.06) } else { 0.0 };
                0.5 + d * 0.4 - rough(x * 1.4, s, 2) * 0.2 - tree
            }
            3 => water + 0.01 - rough(x * (2.2 + d), s, 6) * (0.46 - d * 0.7),
            4 => 0.52 + d * 0.5 - ((x * (1.6 - d * 0.6) + s as f32).sin() * 0.5 + 0.5).powf(1.6) * 0.16,
            _ => {
                let cell = (x * (22.0 - d * 24.0)).floor() as i32;
                0.72 + d * 0.3 - rand(cell, s).powf(1.5) * (0.36 - d * 0.3)
            }
        }
    };
    let lines: Vec<Vec<f32>> =
        (0..layers).map(|l| (0..w).map(|x| ridge(l, x as f32 / wf)).collect()).collect();
    let (sx, sy) = (0.2 + rand(1, seed) * 0.6, 0.2 + rand(2, seed) * 0.2);
    let land = |x: u32, fy: f32| {
        let fx = x as f32 / wf;
        let mut c = mix(top, low, (fy / 0.62).powf(1.2));
        let away = ((fx - sx) * aspect).hypot(fy - sy);
        c = mix(c, sun, (-away * 7.0).exp() * if dark { 0.25 } else { 0.6 });
        c = mix(c, sun, (0.045 - away) * soft);
        if dark {
            let (cx, cy) = ((fx * aspect * 90.0) as i32, (fy * 90.0) as i32);
            let star = rand(cx * 131 + cy, seed + 7);
            let at = (fx * aspect * 90.0).fract().hypot((fy * 90.0).fract() - 0.5);
            if star > 0.96 {
                c = mix(c, [255.0; 3], (0.35 - at) * 4.0 * (star - 0.95) * 20.0);
            }
        } else if kind != 4 {
            // Dünne Wolkenstreifen
            let cloud = noise(fx * aspect * 2.5 + fy * 3.0, seed + 50) * noise(fy * 24.0, seed + 51);
            c = mix(c, [255.0; 3], (cloud - 0.3) * 0.7 * (1.0 - fy * 1.6).max(0.0));
        }
        for (l, line) in lines.iter().enumerate() {
            let depth = fy - line[x as usize];
            if depth <= -1.0 / soft {
                continue;
            }
            let t = if layers > 1 { l as f32 / (layers - 1) as f32 } else { 0.55 };
            let mut ground = mix(far, near, t);
            // Dunst im Tal, Licht auf den Kanten
            ground = mix(ground, low, (depth * 2.4).min(0.55) * (1.0 - t));
            ground = mix(ground, sun, (0.22 - depth * 5.0).max(0.0) * (1.0 - t * 0.7));
            if kind == 0 && l < 2 && !dark {
                ground = mix(ground, [250.0; 3], (0.07 - depth - rough(fx * 40.0, seed, 3) * 0.07) * 14.0);
            }
            if kind == 5 {
                let (gx, gy) = (fx * aspect * 130.0, fy * 110.0);
                let lit = rand(gx as i32 * 977 + gy as i32, seed + l as u32) > 0.72;
                if lit && depth > 0.012 && gx.fract() > 0.35 && gy.fract() > 0.45 {
                    ground = mix(ground, hex(0xFFD98A), 0.75);
                }
            }
            c = mix(c, ground, depth * soft + 1.0);
        }
        c
    };
    RgbImage::from_fn(w, h, |x, y| {
        let fy = y as f32 / hf;
        if fy < water {
            return rgb(land(x, fy));
        }
        // Spiegelung mit leichten Wellen, nach vorn dunkler
        let deep = (fy - water) / (1.0 - water);
        let wave = (noise(fy * 160.0 / (0.4 + deep), seed + 9) - 0.5) * 0.05 * (0.2 + deep);
        let shift = (wave * wf * 0.35) as i32;
        let from = (x as i32 + shift).clamp(0, w as i32 - 1) as u32;
        let mut c = land(from, (2.0 * water - fy + wave).clamp(0.0, water - 0.002));
        c = mix(c, near, 0.14 + deep * 0.4);
        let glint = noise(x as f32 / wf * aspect * 60.0, seed + (fy * 150.0) as u32);
        let path = 1.0 - ((x as f32 / wf - sx) * aspect).abs() / (0.05 + deep * 0.16);
        rgb(mix(c, sun, (glint - 0.45) * path.max(0.0) * 1.4))
    })
}

/// Einfaches gezeichnetes Gesicht.
pub fn face(i: usize, size: u32) -> RgbImage {
    const SKIN: [u32; 5] = [0xF6CFB2, 0xE3AC84, 0xB97A52, 0x8A5536, 0xFADCC6];
    const HAIR: [u32; 6] = [0x3A2618, 0x171418, 0xC98F45, 0x8C3F22, 0x6B6B72, 0x54351F];
    const BACK: [u32; 6] = [0x9CC9F0, 0xF7C6A3, 0xB6DDB4, 0xD9C2F0, 0xF8DE94, 0xF3B4BE];
    const SHIRT: [u32; 5] = [0x4250AF, 0xD9534F, 0x2E8B6F, 0xF2F2F2, 0x34495E];
    let skin = hex(SKIN[i * 3 % SKIN.len()]);
    let (hair, back) = (hex(HAIR[i * 5 % HAIR.len()]), hex(BACK[i % BACK.len()]));
    let shirt = hex(SHIRT[(i * 2 + 1) % SHIRT.len()]);
    let (long, s) = (i % 2 == 0, size as f32);
    RgbImage::from_fn(size, size, |px, py| {
        let (x, y) = (px as f32 / s - 0.5, py as f32 / s);
        let edge = s / 2.0;
        // Wie weit innerhalb einer Ellipse, an der Kante geglättet
        let oval = |cx: f32, cy: f32, rx: f32, ry: f32| {
            ((1.0 - ((x - cx) / rx).hypot((y - cy) / ry)) * rx.min(ry) * edge * 2.0).clamp(0.0, 1.0)
        };
        let mut c = mix(back, [255.0; 3], (0.6 - y) * 0.5);
        if long {
            c = mix(c, hair, oval(0.0, 0.52, 0.285, 0.36));
        }
        c = mix(c, shirt, oval(0.0, 1.08, 0.42, 0.28));
        c = mix(c, mix(skin, hair, 0.18), oval(0.0, 0.76, 0.085, 0.14));
        c = mix(c, hair, oval(0.0, 0.36, 0.25, 0.24));
        for side in [-1.0, 1.0] {
            c = mix(c, skin, if long { 0.0 } else { oval(side * 0.215, 0.5, 0.035, 0.05) });
        }
        let parting = if i % 3 == 0 { x * 0.35 } else { -x.abs() * 0.3 + 0.04 };
        let hairline = ((y - 0.335 - parting) * edge * 2.0).clamp(0.0, 1.0);
        c = mix(c, skin, oval(0.0, 0.48, 0.21, 0.25) * hairline);
        for side in [-1.0, 1.0] {
            c = mix(c, hex(0xE88F82), oval(side * 0.125, 0.56, 0.045, 0.03) * 0.35);
            c = mix(c, hex(0x2A2226), oval(side * 0.085, 0.475, 0.017, 0.024));
            c = mix(c, hair, oval(side * 0.085, 0.425, 0.042, 0.009));
        }
        let smile = oval(0.0, 0.575, 0.08, 0.06) * ((y - 0.59) * edge * 2.0).clamp(0.0, 1.0);
        rgb(mix(c, hex(0xB8423F), smile))
    })
}
