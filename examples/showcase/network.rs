//! Five live scenes. The middle desktop's four neighbours surround it.

use super::canvas::{Canvas, GOLD, INK, MINT};
use anyhow::Result;
use image::{
    Delay, Frame, RgbaImage,
    codecs::gif::{GifEncoder, Repeat},
};
use sprites::{Controls, Desktop, Gravity, Id, Original, Scene, ScreenEdges, Source, Sprite, Window};
use std::{fs::File, path::Path, time::Duration};

pub(super) const W: i32 = 230;
pub(super) const H: i32 = 134;
const ORIGINS: [(i32, i32); 5] = [(290, 222), (564, 222), (290, 412), (290, 32), (16, 222)];
const ACCENTS: [u32; 5] = [0xc2aaff, MINT, 0xff91ba, 0x84dcff, GOLD];
pub(super) const FRAMES: i32 = 256;

fn text(c: &mut Canvas, left: i32, top: i32, s: &str, scale: i32, color: u32) {
    for (i, letter) in s.chars().enumerate() {
        let rows = match letter {
            'S' => [15, 16, 16, 14, 1, 1, 30],
            'P' => [30, 17, 17, 30, 16, 16, 16],
            'R' => [30, 17, 17, 30, 20, 18, 17],
            'I' => [31, 4, 4, 4, 4, 4, 31],
            'T' => [31, 4, 4, 4, 4, 4, 4],
            'E' => [31, 16, 16, 30, 16, 16, 31],
            'O' | '0' => [14, 17, 17, 17, 17, 17, 14],
            'N' => [17, 25, 25, 21, 19, 19, 17],
            'L' => [16, 16, 16, 16, 16, 16, 31],
            'A' => [14, 17, 17, 31, 17, 17, 17],
            'V' => [17, 17, 17, 17, 17, 10, 4],
            'Y' => [17, 17, 10, 4, 4, 4, 4],
            'M' => [17, 27, 21, 21, 17, 17, 17],
            '-' => [0, 0, 0, 31, 0, 0, 0],
            '1' => [4, 12, 4, 4, 4, 4, 14],
            '2' => [14, 17, 1, 2, 4, 8, 31],
            '3' => [30, 1, 1, 14, 1, 1, 30],
            '4' => [2, 6, 10, 18, 31, 2, 2],
            '5' => [31, 16, 16, 30, 1, 1, 30],
            '6' => [14, 16, 16, 30, 17, 17, 14],
            '7' => [31, 1, 2, 4, 8, 8, 8],
            '8' => [14, 17, 17, 14, 17, 17, 14],
            '9' => [14, 17, 17, 15, 1, 1, 14],
            _ => [0; 7],
        };
        for (y, row) in rows.into_iter().enumerate() {
            for x in 0..5 {
                if row & (16 >> x) != 0 {
                    c.rect(left + (6 * i as i32 + x) * scale, top + y as i32 * scale, scale, scale, color);
                }
            }
        }
    }
}

fn sparkle(c: &mut Canvas, x: i32, y: i32, r: i32, color: u32) {
    c.rect(x - r, y, r * 2 + 1, 1, color);
    c.rect(x, y - r, 1, r * 2 + 1, color);
    c.rect(x - 1, y - 1, 3, 3, color);
}

fn backdrop() -> Canvas {
    let mut c = Canvas(RgbaImage::new(810, 562));
    c.rect(0, 0, 810, 562, 0x12122c);
    for i in 0..480 {
        let x = (i * 997 + i * i * 7) % 810;
        let y = (i * 337 + i * i * 13) % 562;
        c.rect(x, y, 2, 2, [0x29284e, 0x484470, 0x383461][i as usize % 3]);
    }
    text(&mut c, 52, 79, "SPRITES", 4, 0x684b9a);
    text(&mut c, 52, 75, "SPRITES", 4, 0xffefdc);
    c.disc(80, 128, 7, 0x214252);
    c.disc(80, 128, 4, MINT);
    text(&mut c, 95, 121, "5 ONLINE", 2, MINT);
    // A little ringed planet.
    c.disc(680, 470, 30, 0x62499d);
    c.disc(676, 465, 25, 0xa67cd9);
    for x in -52i32..=52 {
        let r = (1.0 - (x as f64 / 52.0).powi(2)).sqrt() * 9.0;
        let y = 470 - x / 3;
        if x.abs() > 29 {
            c.rect(680 + x, y - r as i32, 1, 3, 0x7d63ae);
        }
        c.rect(680 + x, y + r as i32, 1, 5, 0xdd8ec4);
        c.rect(680 + x, y + r as i32, 1, 2, GOLD);
    }
    c
}

fn wallpaper(index: usize) -> Canvas {
    let mut c = Canvas(RgbaImage::new(W as u32, H as u32));
    let palette = [
        [0x252151, 0x342765, 0x553581, 0x77418a, 0xb05a98, 0xf28791, 0x453669, 0x292041],
        [0x124556, 0x176272, 0x258383, 0x48a190, 0x86c89f, 0xcbe3ac, 0x275762, 0x162f48],
        [0x583776, 0x854882, 0xb65888, 0xe47688, 0xfba189, 0xffce90, 0x604779, 0x332955],
        [0x212554, 0x2c3b75, 0x385892, 0x487db7, 0x79afd1, 0xc4dfe5, 0x4f609a, 0x2f376c],
        [0x944b7c, 0xc56684, 0xf4867d, 0xffa883, 0xffc685, 0xffdf97, 0xac5e79, 0x643960],
    ][index];
    for (i, &col) in palette[..6].iter().enumerate() {
        c.rect(0, i as i32 * 17, W, H, col);
    }
    for i in 0..42 {
        let x = (i * 47 + index as i32 * 17) % W;
        let y = (i * i * 11 + i * 9 + 7) % 73;
        if index == 0 || index == 3 {
            c.rect(x, y, 1, 1, 0xd6d5ff);
        } else if i % 4 == 0 {
            c.rect(x, y, 22 + i % 15, 2, palette[(y / 17 + 1) as usize]);
        }
    }
    let (sx, sy) = [(186, 22), (185, 58), (57, 75), (47, 28), (46, 60)][index];
    c.disc(sx, sy, if index == 2 { 24 } else { 15 }, 0xffecbc);
    if index == 0 {
        c.disc(sx + 6, sy - 5, 13, palette[1]);
    }
    for x in 0..W {
        let peak = 68 + ((x - 44).abs() / 2).min((x - 172).abs() * 2 / 3 + 9);
        c.rect(x, peak, 1, H, palette[6]);
        if index == 3 && peak < 84 + (x / 5) % 5 {
            c.rect(x, peak, 1, 85 + (x / 5) % 5 - peak, 0xf5e0ed);
        }
        let hill = 94 + ((x - 98).abs() / 4).min((x - 204).abs() / 3 - 15);
        c.rect(x, hill, 1, H, palette[7]);
    }
    if index == 0 {
        for i in 0..21 {
            let x = i * 12 - 3;
            let y = 77 + i * 17 % 39;
            c.rect(x, y, 16, 68, palette[7]);
            c.rect(x + 4, y - 5, 7, 5, palette[7]);
            for j in 0..18 {
                if (j + i * 13) % 4 == 0 {
                    c.rect(x + 3 + j % 2 * 5, y + 4 + j / 2 * 6, 3, 3, 0xfda088);
                }
            }
        }
    } else if index == 2 {
        c.rect(0, 93, W, 42, 0x805288);
        for i in 0..40 {
            c.rect((i * 73) % W, 94 + i, 31, 1, 0xb5689b);
            c.rect(sx - 27 + i * 7 % 23, 94 + i, 31 - i / 2, 1, 0xffb28f);
        }
    } else {
        for i in 0..21 {
            let x = (i * 41) % W;
            let top = 68 + (i * 31 + index as i32 * 11) % 56;
            for dy in 0..52 {
                let extent = dy / 5 + dy % 12 / 3;
                c.rect(x - extent, top + dy, 2 * extent + 1, 1, palette[7]);
            }
        }
    }
    c
}

fn panel(c: &mut Canvas, i: usize, screen: Canvas, lit: bool) {
    let (x, y) = ORIGINS[i];
    let trim = if lit { 0xfff6eb } else { ACCENTS[i] };
    c.rect(x, y - 13, W + 8, H + 23, 0x0b0d20);
    c.rect(x - 5, y - 17, W + 10, H + 20, trim);
    c.rect(x - 3, y - 19, W + 6, H + 24, trim);
    c.rect(x - 3, y - 2, W + 6, H + 5, INK);
    text(c, x + 4, y - 14, &format!("{:02}", i + 1), 1, INK);
    for j in 0..3 {
        c.rect(x + W - 24 + j * 8, y - 13, 5, 5, INK);
    }
    image::imageops::replace(&mut c.0, &screen.0, x.into(), y.into());
}

fn player(c: &mut Canvas, window: Window, tick: i32, accent: u32) {
    let [x, y, r, _] = window.bounds;
    c.rect(x + 4, y + 4, r - x, 42, 0x201c37);
    c.rect(x, y, r - x, 42, INK);
    c.rect(x + 2, y + 2, r - x - 4, 33, 0x40355f);
    c.rect(x + 2, y + 2, r - x - 4, 2, 0xccb9ff);
    c.disc(x + 20, y + 20, 13, INK);
    c.disc(x + 20, y + 20, 6, accent);
    c.disc(x + 20, y + 20, 2, INK);
    for i in 0..26 {
        let phase = (tick + 3 * i) as f32 * std::f32::consts::TAU / 32.0;
        let n = (3.5 + phase.sin() * 2.0 + (phase * 2.0).cos()) as i32;
        for j in 0..n {
            c.rect(x + 41 + i * 5, y + 22 - j * 3, 3, 2, if j < 4 { accent } else { 0xfff2bf });
        }
    }
    c.rect(x + 41, y + 29, 128, 2, 0x786495);
    c.rect(x + 41, y + 29, tick / 2, 2, 0xffecde);
}

// The pointer lifts Pip by the scarf, then releases with 13 pixels of travel in the last 40 ms.
fn toss(scene: &mut Scene, id: Id, frame: i32, direction: i32, time: Duration) -> (i32, i32) {
    let lift = frame.min(10);
    let x = W / 2 + direction * (37 - 3 * lift + 13 * (frame - lift));
    let y = 80 - 3 * lift;
    if frame == 13 {
        scene.set_gravity(Gravity::Off);
    }
    let (body, desktop) = scene.input(id).unwrap();
    match frame {
        0 => body.press((x, y), time),
        13 => body.release((x, y), desktop, time),
        _ => body.drag((x, y), desktop, time),
    }
    (x, y)
}

// Animate a pulse on the actual link used, including the return trip.
fn link(c: &mut Canvas, i: usize, pulse: Option<(i32, bool)>) {
    let (x, y) = ORIGINS[0];
    let (u, v) = ORIGINS[i];
    let dx = (u - x).signum();
    let dy = (v - y).signum();
    let center = ((x + u + W) / 2, (y + v) / 2 + if dy == 0 { 50 } else { H / 2 - 7 });
    let point = |n| (center.0 + dx * n, center.1 + dy * n);
    for n in -22..=22 {
        let (a, b) = point(n);
        c.rect(a - 2, b - 2, 5, 5, 0x3e385d);
    }
    for n in [-10, 0, 10] {
        let (a, b) = point(n);
        c.rect(a - 1, b - 1, 3, 3, 0x9b8fbd);
    }
    if let Some((age, outward)) = pulse {
        for j in 0..3 {
            let (a, b) = point(((age - 2) * 6 - j * 6) * if outward { 1 } else { -1 });
            c.disc(a, b, 4 - j, if j == 0 { 0xfff6eb } else { ACCENTS[i] });
        }
    }
}

const WINDOW: Window = Window { id: 1, solid: true, bounds: [24, 97, 206, 185] };

pub(super) fn desktop(i: usize) -> Result<Desktop> {
    let desktop = Desktop::new([[0, 0, W, H]])?;
    Ok(if matches!(i, 1 | 4) { desktop.with_windows(vec![WINDOW]) } else { desktop })
}

pub(super) struct Screen {
    index: usize,
    background: Canvas,
    glint: Sprite,
}

impl Screen {
    pub fn new(index: usize, scene: &mut Scene) -> Result<Self> {
        if matches!(index, 1 | 4) {
            scene.set_screen_edges(ScreenEdges::WrapSides);
        } else {
            scene.set_screen_edges(ScreenEdges::Wrap);
            scene.set_gravity(Gravity::Off);
        }
        let glint = Original::Glint.load()?;
        if index == 0 {
            scene.add(&glint, (103, 38), None, None);
        } else if index == 3 {
            let wisp = Original::Wisp.load()?;
            scene.add(&wisp, (W / 2 - wisp.dimensions().0 as i32 / 2, 49), None, None);
        } else if index == 4 {
            scene.add(&Original::Pip.load()?, (133, 64), None, None);
        }
        Ok(Self { index, background: wallpaper(index), glint })
    }

    // Each desktop acts on the characters it actually has, including visitors.
    pub fn frame(&self, scene: &mut Scene, step: i32, live: bool) -> Option<Canvas> {
        let tick = step % FRAMES;
        let time = Duration::from_millis(step as u64 * 40);
        let find =
            |who| scene.frames().map(|(id, _, _)| id).find(|&id| scene.get(id).unwrap().sprite().source() == Some(&Source::Original(who)));
        let fox = find(Original::Pip);
        let light = find(Original::Wisp);
        let side = matches!(self.index, 1 | 4);
        let mut pointer = None;
        if let Some(id) = fox {
            for (start, direction) in [(11, 1), (176, -1)] {
                if (start..=start + 13).contains(&tick) {
                    pointer = Some(toss(scene, id, tick - start, direction, time));
                }
            }
        } else if side {
            scene.set_gravity(Gravity::On);
        }
        if let Some(id) = light {
            // With a real network, brake when Wisp reaches the middle of the
            // destination. A fixed timer could try to stop it while still in transit.
            let y = scene.get(id).unwrap().position().1;
            let brake = (self.index == 2 && tick < 121 && y >= 48) || (self.index == 3 && tick > 121 && y <= 64);
            match tick {
                61 | 121 => scene.control(Some((id, Controls { up: tick == 121, down: tick == 61, ..Default::default() }))),
                _ if live && brake => scene.control(Some((id, Controls::default()))),
                100 | 160 if !live => scene.control(Some((id, Controls::default()))),
                105 | 165 if !live => scene.control(None),
                _ => {}
            }
        }
        if self.index == 0 && matches!(tick, 168 | 233) {
            scene.add(&self.glint, (103, 38), None, None);
        }
        if !live && step < FRAMES {
            return None;
        }
        let mut screen = Canvas(self.background.0.clone());
        if side {
            player(&mut screen, WINDOW, tick, ACCENTS[self.index]);
        }
        screen.draw(scene);
        if let Some((x, y)) = pointer {
            screen.pointer(x, y, true);
        }
        Some(screen)
    }
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub panels: Vec<Canvas>,
    pub crossing: Option<(usize, usize)>,
    pub latency_ms: Option<u16>,
}

pub(super) fn record(path: &Path, mut advance: impl FnMut(i32) -> Result<Snapshot>) -> Result<()> {
    let sky = backdrop();
    let mut gif = GifEncoder::new_with_speed(File::create_new(path)?, 10);
    gif.set_repeat(Repeat::Infinite)?;
    let mut pulse = None;
    let mut route = Vec::new();
    // Play one lap before recording so the loop opens with Pip facing the way he landed.
    for step in 0..2 * FRAMES {
        let tick = step % FRAMES;
        let snapshot = advance(step)?;
        if let Some((from, to)) = snapshot.crossing {
            if step >= FRAMES {
                route.push((from + 1, to + 1));
                let latency = snapshot.latency_ms.map(|ms| format!("  {ms} ms")).unwrap_or_default();
                println!("{:.2}s  {} -> {}{latency}", tick as f32 * 0.04, from + 1, to + 1);
            }
            pulse = Some((step, from, to));
        }
        if step < FRAMES {
            continue;
        }
        let mut frame = Canvas(sky.0.clone());
        for (j, (x, y)) in [(611, 71), (749, 132), (89, 435), (175, 492), (569, 494), (42, 151)].into_iter().enumerate() {
            let r = 2 + ((tick + 11 * j as i32) % 64 - 32).abs() / 8;
            let x = if j == 2 && snapshot.latency_ms.is_some() { 210 } else { x };
            sparkle(&mut frame, x, y, r, if j % 2 == 0 { GOLD } else { 0x9186cd });
        }
        let active = pulse.filter(|(start, _, _)| step - start < 6);
        if let Some(ms) = snapshot.latency_ms {
            text(&mut frame, 62, 410, "LIVE RELAY", 2, MINT);
            let readout = if ms == 0 { "--- MS".to_string() } else { format!("{ms:>3} MS") };
            text(&mut frame, 67, 439, &readout, 3, if active.is_some() { GOLD } else { 0xffefdc });
            for i in 0..8 {
                let color = route.get(i).map_or(0x3e385d, |&(_, to)| ACCENTS[to - 1]);
                frame.rect(62 + 15 * i as i32, 474, 12, 4, color);
            }
        }
        for i in 1..5 {
            let via = active.filter(|&(_, from, to)| i == from || i == to);
            link(&mut frame, i, via.map(|(start, _, to)| (step - start, i == to)));
        }
        anyhow::ensure!(snapshot.panels.len() == 5, "missing desktop");
        for (i, screen) in snapshot.panels.into_iter().enumerate() {
            panel(&mut frame, i, screen, active.is_some_and(|(_, _, to)| to == i));
        }
        gif.encode_frame(Frame::from_parts(frame.0, 0, 0, Delay::from_numer_denom_ms(40, 1)))?;
    }
    anyhow::ensure!(route == [(5, 1), (1, 2), (4, 1), (1, 3), (3, 1), (1, 4), (2, 1), (1, 5)], "unexpected crossings: {route:?}");
    Ok(())
}
