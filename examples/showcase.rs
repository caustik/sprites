//! Render repeatable scenes at native resolution using the desktop simulation.
//! The windows are illustrated stand-ins. No desktop access is required.

use std::fs::File;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, RgbaImage};
use sprites::{Action, Controls, Desktop, Gravity, Scene, ScreenEdges, Sprite, Window};

#[path = "showcase/canvas.rs"]
mod canvas;
#[path = "showcase/friends.rs"]
mod friends;
#[path = "showcase/network.rs"]
mod network;

use canvas::{Canvas, FLOOR, GOLD, INK, MINT};

const SKY: u32 = 0x1d1d44;
const PINK: u32 = 0xff8e90;

impl Canvas {
    fn night() -> Self {
        let mut c = Self(RgbaImage::new(480, 244));
        for (i, col) in [SKY, 0x282452, 0x372c64, 0x4a3773, 0x604787, 0x825391, 0xaa6195, 0xd47892, 0xef978f].iter().enumerate() {
            c.rect(0, if i == 0 { 0 } else { 44 + i as i32 * 17 }, 480, 62, *col);
        }
        for i in 0..82 {
            let x = (i * 127 + 73) % 480;
            let y = (i * i * 11 + i * 3 + 13) % 142;
            if i % 9 == 0 {
                c.rect(x - 2, y, 5, 1, 0xecafd7);
                c.rect(x, y - 2, 1, 5, 0xecafd7);
            }
            c.rect(x, y, 1, 1, if i % 4 == 0 { 0xffedca } else { 0x9783c9 });
        }
        c.disc(416, 35, 16, GOLD);
        c.disc(423, 29, 14, SKY);
        for i in 0..24 {
            let x = (i * 113 + 19) % 520 - 46;
            let y = 140 + (i * 13 % 48);
            c.rect(x, y, 21 + i * 3 % 43, 2, 0xd58bb0);
        }
        // Lit roofs against the last band of sunset.
        for i in 0..25 {
            let x = i * 21 - 5;
            let y = 190 - (i * 17 + i * i * 7) % 35;
            c.rect(x, y, 21, 80, 0x463464);
            c.rect(x + 2, y - 5, 9, 6, 0x463464);
            for j in 0..15 {
                if (j * 7 + i) % 4 == 0 {
                    c.rect(x + 3 + j % 3 * 5, y + 6 + j / 3 * 7, 2, 3, 0xdb8c94);
                }
            }
        }
        for i in 0..34 {
            let x = i * 15 - 5;
            let y = 213 - (i * 27 + i * i * 3) % 31;
            c.rect(x, y, 15, 60, 0x282344);
            for j in 0..5 {
                if (i + j) % 3 == 0 {
                    c.rect(x + 4 + j % 2 * 6, y + 4 + j / 2 * 7, 3, 3, 0xe9ab81);
                }
            }
        }
        c.rect(0, FLOOR, 480, 12, INK);
        c.rect(0, FLOOR, 480, 2, 0xb1a2df);
        c.rect(0, FLOOR + 2, 480, 2, 0x635181);
        for x in (0..480).step_by(24) {
            c.rect(x, FLOOR, 2, 4, 0x382b58);
        }
        c
    }

    fn window(&mut self, window: Window, tick: i32) {
        let [x, y, r, b] = window.bounds;
        let (w, h) = (r - x, b - y);
        self.rect(x + 5, y + 6, w, h, 0x241d40);
        self.rect(x + 2, y, w - 4, h, INK);
        self.rect(x, y + 2, w, h - 4, INK);
        self.rect(x + 2, y + 2, w - 4, h - 4, 0xbab2ed);
        self.rect(x + 2, y + 2, w - 4, 2, 0xffe2e4);
        for (i, c) in [PINK, GOLD, MINT].into_iter().enumerate() {
            self.rect(x + 8 + i as i32 * 8, y + 7, 5, 5, INK);
            self.rect(x + 8 + i as i32 * 8, y + 7, 4, 4, c);
        }
        self.rect(x + w - 18, y + 9, 9, 2, 0x594b87);
        self.rect(x + 2, y + 15, w - 4, h - 17, INK);
        if window.id == 1 {
            // A record, its spindle and a small dancing spectrum.
            self.rect(x + 4, y + 17, w - 8, h - 21, 0x30294f);
            self.disc(x + 38, y + 49, 24, INK);
            self.disc(x + 38, y + 49, 19, 0x49406c);
            self.disc(x + 38, y + 49, 17, 0x242042);
            self.disc(x + 38, y + 49, 9, PINK);
            self.disc(x + 38, y + 49, 3, INK);
            for i in 0..18 {
                let bars = 2 + ((tick as f32 * 0.14 + i as f32 * 0.5).sin() * 1.6 + (i as f32 * 0.42).cos() * 1.2 + 3.0) as i32;
                for segment in 0..bars {
                    let col = if segment > 5 {
                        PINK
                    } else if segment > 3 {
                        GOLD
                    } else {
                        MINT
                    };
                    self.rect(x + 77 + i * 5, y + 58 - segment * 4, 3, 3, col);
                }
            }
            self.rect(x + 77, y + 70, 88, 2, 0x695890);
            self.rect(x + 77, y + 70, (tick / 2) % 88, 2, 0xffcfbd);
            self.rect(x + 77 + (tick / 2) % 88, y + 68, 4, 6, 0xffcfbd);
        } else {
            self.rect(x + 4, y + 17, w - 8, h - 21, 0xffaa93);
            self.rect(x + 4, y + 17, w - 8, 12, 0xef899a);
            self.disc(x + 117, y + 40, 15, 0xffe694);
            for dx in 4..w - 4 {
                let top = 30 + ((dx - 51).abs() * 2 / 3).min((dx - 151).abs() / 2 + 9).min(30);
                self.rect(x + dx, y + top, 1, h - top - 4, if dx < 51 { 0xa46691 } else { 0x77538b });
                if top < 37 {
                    self.rect(x + dx, y + top, 1, 4, 0xffdec4);
                }
                let shore = 44 + (dx - 15).abs().min((dx - 130).abs() + 12) / 3;
                self.rect(x + dx, y + shore, 1, h - shore - 4, 0x493d75);
            }
            self.rect(x + 4, b - 17, w - 8, 13, 0x628bb9);
            for i in 0..10 {
                self.rect(x + 98 + (i * 7) % 30, b - 17 + i, 8, 1, 0xffd4ae);
            }
        }
    }

    // The keyboard preview lights the same held state that drives the scene.
    fn keys(&mut self, controls: Controls) {
        let mut left = 16;
        for (pressed, direction) in [(controls.left, -1), (controls.down, 0), (controls.right, 1), (controls.jump, 2)] {
            let width = if direction == 2 { 44 } else { 18 };
            let top = if pressed { 17 } else { 15 };
            self.rect(left, 15, width, 20, INK);
            self.rect(left + 1, top + 1, width - 2, 15, if pressed { MINT } else { 0x51487a });
            let color = if pressed { INK } else { 0xbab2ed };
            let (x, y) = (left + width / 2, top + 8);
            if direction == 2 {
                self.rect(x - 13, y + 2, 26, 2, color);
                for i in [-13, 11] {
                    self.rect(x + i, y - 1, 2, 3, color);
                }
            } else {
                for i in -4i32..=4 {
                    let n = if i.abs() <= 1 { -4 } else { 3 - i.abs() };
                    let len = 6 - i.abs() - n;
                    match direction {
                        -1 => self.rect(x - n - len, y + i, len, 1, color),
                        0 => self.rect(x + i, y + n, 1, len, color),
                        _ => self.rect(x + n, y + i, len, 1, color),
                    }
                }
            }
            left += width + 3;
        }
    }
}

fn layout(windows: &[Window]) -> Desktop {
    Desktop::new([[0, 0, 480, FLOOR]]).unwrap().with_windows(windows.to_vec())
}

fn render(path: &Path, frames: i32, draw: impl FnMut(&mut Canvas, i32, Duration)) -> Result<()> {
    render_on(path, &Canvas::night(), frames, draw)
}

fn render_on(path: &Path, sky: &Canvas, frames: i32, mut draw: impl FnMut(&mut Canvas, i32, Duration)) -> Result<()> {
    let mut gif = GifEncoder::new_with_speed(File::create_new(path)?, 10);
    gif.set_repeat(Repeat::Infinite)?;
    for tick in 0..frames {
        let mut frame = Canvas(sky.0.clone());
        draw(&mut frame, tick, Duration::from_millis(tick as u64 * 30));
        gif.encode_frame(Frame::from_parts(frame.0, 0, 0, Delay::from_numer_denom_ms(30, 1)))?;
    }
    Ok(())
}

// The record player slides back in time to catch the passenger.
fn encore(path: &Path, pip: &Sprite, star: &Sprite, wisp: &Sprite) -> Result<()> {
    let player = |x| Window { id: 1, solid: true, bounds: [x, 102, x + 182, 190] };
    let landscape = Window { id: 2, solid: true, bounds: [274, 121, 457, 203] };
    let start = player(80);
    let mut scene = Scene::new(layout(&[start, landscape]));
    let height = pip.dimensions().1 as i32;
    let base = scene.add(pip, (207, FLOOR - height), None, None);
    scene.add(pip, (207, start.bounds[1] - height), None, None);
    let courier = scene.add(wisp, (350, landscape.bounds[1] - wisp.dimensions().1 as i32), None, None);
    render(path, 176, |frame, tick, now| {
        scene.advance(now);
        // Hold Space through the jump so the player can pass the lower fox.
        if tick == 62 {
            scene.control(Some((base, Controls { jump: true, ..Default::default() })));
        }
        let ease = |from: i32, to: i32| {
            let t = f64::from((tick - from).clamp(0, to - from)) / f64::from(to - from);
            (70.0 * t * t * (3.0 - 2.0 * t)).round() as i32
        };
        let window = player(start.bounds[0] - ease(20, 34) + ease(71, 81));
        scene.relayout(layout(&[window, landscape]));

        // Fly a star over to the passenger, then return to the picture frame.
        if tick >= 96 {
            let keys = Controls {
                up: tick < 108,
                left: (100..120).contains(&tick),
                right: (124..144).contains(&tick),
                down: (144..156).contains(&tick),
                ..Default::default()
            };
            scene.control(Some((courier, keys)));
        }
        if tick == 125 {
            scene.add(star, (214, 31), None, None);
        }
        frame.window(window, tick);
        frame.window(landscape, tick);
        frame.draw(&scene);
        let reach = (16 - tick).max(tick - 85).clamp(0, 12);
        frame.pointer(window.bounds[0] + 82 - 15 * reach, 110 + 5 * reach, (18..84).contains(&tick));
    })
}

fn ledges(path: &Path, pip: &Sprite, star: &Sprite) -> Result<()> {
    let mut scene = Scene::new(layout(&[]));
    let fox = scene.add(pip, (46, 15), None, None);
    scene.add(pip, (365, 25), None, None);
    scene.add(star, (120, 30), None, None);
    render(path, 154, |frame, tick, now| {
        // Pull the record player away. Lower the landscape fast enough to
        // leave a gap, then raise it under the other fox.
        let slide = (tick - 28).clamp(0, 12) * 11 - (tick - 92).clamp(0, 22) * 6;
        let y = 84 + (tick - 62).clamp(0, 3) * 20 - (tick - 106).clamp(0, 20) * 3;
        let windows = [
            Window { id: 1, solid: true, bounds: [26 + slide, 98, 208 + slide, 186] },
            Window { id: 2, solid: true, bounds: [273, y, 456, y + 82] },
        ];
        scene.advance(now);
        scene.relayout(layout(&windows));
        scene.control(Some((fox, Controls { right: (53..72).contains(&tick), ..Default::default() })));
        for w in windows.into_iter().rev() {
            frame.window(w, tick);
        }
        frame.draw(&scene);
    })
}

fn controls(path: &Path, pip: &Sprite, star: &Sprite) -> Result<()> {
    let windows = [Window { id: 1, solid: true, bounds: [16, 144, 198, 232] }, Window { id: 2, solid: true, bounds: [257, 128, 440, 210] }];
    let mut scene = Scene::new(layout(&windows));
    let fox = scene.add(pip, (46, 54), None, None);
    scene.add(star, (326, 25), None, None);
    render(path, 158, |frame, tick, now| {
        let keys = Controls {
            right: (22..72).contains(&tick),
            jump: (43..57).contains(&tick),
            down: (92..102).contains(&tick),
            left: (113..137).contains(&tick),
            ..Default::default()
        };
        scene.advance(now);
        scene.control(Some((fox, keys)));
        for w in windows {
            frame.window(w, tick);
        }
        frame.keys(keys);
        frame.draw(&scene);
    })
}

fn stacks(path: &Path, pip: &Sprite) -> Result<()> {
    let ledge = |y| Window { id: 2, bounds: [205, y, 454, y + 84], solid: true };
    let mut scene = Scene::new(layout(&[ledge(136)]));
    let mut drop_pair = |x, floor, offset| {
        let base = scene.add(pip, (x, floor - pip.dimensions().1 as i32), None, None);
        scene.add(pip, (x + offset, 30), None, None);
        base
    };
    let base = drop_pair(94, FLOOR, 0);
    drop_pair(252, 136, -20);
    drop_pair(366, 136, 35);
    render(path, 144, |frame, tick, now| {
        scene.advance(now);
        // Let the passenger land again before walking out from under it.
        let keys = Controls { jump: tick == 42, left: (106..115).contains(&tick), ..Default::default() };
        scene.control(Some((base, keys)));
        let lift = (tick - 76).clamp(0, 12) * 4 - (tick - 100).clamp(0, 3) * 16;
        let window = ledge(136 - lift);
        scene.relayout(layout(&[window]));
        frame.window(window, tick);
        frame.draw(&scene);
    })
}

fn visits(path: &Path, pip: &Sprite, star: &Sprite, wisp: &Sprite) -> Result<()> {
    let windows = [Window { id: 1, solid: true, bounds: [35, 144, 217, 232] }, Window { id: 2, solid: true, bounds: [259, 128, 442, 210] }];
    let mut scene = Scene::new(layout(&windows));
    let fox = scene.add(pip, (85, 18), None, None);
    // Script one shuffle round so every render gets the same three guests.
    let mut guests = [(star, 163, None), (wisp, 296, Some(10)), (pip, 87, None)].into_iter();
    render(path, 188, |frame, tick, now| {
        scene.advance(now);
        if tick > 0
            && tick % 34 == 0
            && let Some((guest, x, seed)) = guests.next()
        {
            scene.add(guest, (x, 15), None, seed);
        }
        let keys = Controls { jump: tick == 132, right: (140..148).contains(&tick), ..Default::default() };
        scene.control(Some((fox, keys)));
        for window in windows {
            frame.window(window, tick);
        }
        frame.draw(&scene);
    })
}

fn play(path: &Path, pip: &Sprite, star: &Sprite, wisp: &Sprite) -> Result<()> {
    let mut scene = Scene::new(layout(&[]));
    let fox = scene.add(pip, (46, 15), None, None);
    let other = scene.add(pip, (300, 199), None, None);
    scene.add(pip, (300, 34), None, None);
    scene.add(star, (390, 50), None, None);
    scene.add(wisp, (250, 42), None, Some(10));
    render(path, 135, |frame, tick, now| {
        scene.advance(now);
        // Hold by the scarf and flick toward the stack.
        let mut marker = None;
        if (36..=52).contains(&tick) {
            let lift = (tick - 36).min(13);
            let flick = (tick - 49).max(0);
            let pointer = (64 + lift + flick * 19, 215 - 4 * lift - flick * 6);
            let (body, desktop) = scene.input(fox).unwrap();
            match tick {
                36 => body.press(pointer, now),
                52 => body.release(pointer, desktop, now),
                _ => body.drag(pointer, desktop, now),
            }
            marker = Some(pointer);
        }
        if tick == 94 {
            scene.perform(other, Action::Jump);
        }
        frame.draw(&scene);
        if let Some((x, y)) = marker {
            frame.disc(x, y, 5, INK);
            frame.disc(x, y, 4, 0xfff6eb);
            frame.disc(x, y, 2, 0x6b5392);
        }
    })
}

fn wrap(path: &Path, pip: &Sprite, star: &Sprite) -> Result<()> {
    let mut scene = Scene::new(layout(&[]));
    scene.set_screen_edges(ScreenEdges::WrapSides);
    let fox = scene.add(pip, (320, 199), None, None);
    let base = scene.add(pip, (204, 199), None, None);
    scene.add(star, (42, FLOOR - star.dimensions().1 as i32), None, None);
    render(path, 146, |frame, tick, now| {
        // One online desktop keeps keyboard control through the crossing.
        scene.advance_local(now, true);
        let keys = Controls {
            right: tick < 64,
            left: (64..68).contains(&tick),
            jump: (43..49).contains(&tick) || (86..92).contains(&tick),
            ..Default::default()
        };
        scene.control(Some((if tick < 86 { fox } else { base }, keys)));
        frame.keys(keys);
        frame.draw(&scene);
    })
}

fn mouse(path: &Path, pip: &Sprite, wisp: &Sprite) -> Result<()> {
    let mut scene = Scene::new(layout(&[]));
    scene.set_gravity(Gravity::Mouse);
    // Two opposite flicks give the pair some tangential speed.
    let frames = 168;
    let travel = 69;
    for (sprite, side, radius) in [(pip, -1, 76), (wisp, 1, 67)] {
        let (w, h) = sprite.dimensions();
        let x = 240 - travel + side * radius - w as i32 / 2;
        let y = 116 - h as i32 / 2;
        let start = (x, y - side * 11);
        let id = scene.add(sprite, start, None, None);
        let (body, desktop) = scene.input(id).unwrap();
        body.press(start, Duration::ZERO);
        body.release((x, y), desktop, Duration::from_millis(30));
    }
    render(path, frames, |frame, tick, now| {
        let angle = std::f64::consts::TAU * f64::from(tick) / f64::from(frames);
        let x = 240 - (f64::from(travel) * angle.cos()).round() as i32;
        let y = 116;
        scene.set_cursor(Some((x, y)));
        scene.advance(now + Duration::from_millis(30));
        frame.draw(&scene);
        frame.pointer(x, y, true);
    })
}

// The same jump command as the Space key. The simulation handles the
// catches, hearts and landings before the next wave.
fn wave(path: &Path, pip: &Sprite, star: &Sprite) -> Result<()> {
    let windows = [Window { id: 1, solid: true, bounds: [24, 144, 206, 232] }, Window { id: 2, solid: true, bounds: [274, 148, 457, 230] }];
    let mut scene = Scene::new(layout(&windows));
    let mut line = Vec::new();
    for window in windows {
        for column in 0..4 {
            let x = window.bounds[0] + 6 + column * 44;
            let y = window.bounds[1] - pip.dimensions().1 as i32;
            line.push((scene.add(pip, (x, y), None, None), x));
        }
    }
    render(path, 104, |frame, tick, now| {
        scene.advance(now);
        for (i, &(fox, x)) in line.iter().enumerate() {
            match tick - i as i32 * 7 {
                10 => {
                    scene.add(star, (x + 9, 10), None, None);
                }
                13 => scene.perform(fox, Action::Jump),
                _ => {}
            }
        }
        for window in windows {
            frame.window(window, tick);
        }
        frame.draw(&scene);
    })
}

// Watch only the receiving desktop. All three visitors come through an open edge.
fn visitors(path: &Path) -> Result<()> {
    use sprites::Original::*;

    let shore = Window { id: 2, solid: true, bounds: [95, 130, 278, 218] };
    let song = Window { id: 1, solid: true, bounds: [287, 141, 469, 229] };
    let mut net = sprites::Network::default();
    let away = net.join(layout(&[]));
    let here = net.join(layout(&[shore, song]));
    net.scene_mut(away).unwrap().set_gravity(Gravity::Off);
    let scene = net.scene_mut(here).unwrap();
    let moss = Moss.load()?;
    scene.add(&moss, (121, 130 - moss.dimensions().1 as i32), None, Some(3));
    let guests = [(10, Pip.load()?, (407, 52), (27, -6)), (50, Pogo.load()?, (32, 81), (-14, -2)), (87, Peep.load()?, (362, 166), (0, 14))];
    render(path, 180, |frame, tick, now| {
        net.advance(now);
        // Give Peep a ride back. Gravity on the other desktop brings the passenger home.
        if tick == 121 {
            net.scene_mut(away).unwrap().set_gravity(Gravity::On);
            let scene = net.scene_mut(here).unwrap();
            let frog = scene
                .frames()
                .map(|(id, _, _)| id)
                .find(|&id| scene.get(id).unwrap().sprite().source() == Some(&sprites::Source::Original(Pogo)));
            scene.perform(frog.expect("Pogo arrived before Peep"), Action::Jump);
        }
        for &(start, ref guest, at, (dx, dy)) in &guests {
            if start == tick {
                let sender = net.scene_mut(away).unwrap();
                let id = sender.add(guest, at, None, None);
                let (body, desktop) = sender.input(id).unwrap();
                body.press(at, now);
                body.release((at.0 + dx, at.1 + dy), desktop, now + Duration::from_millis(40));
            }
        }
        frame.window(shore, tick);
        frame.window(song, tick);
        frame.draw(net.scene(here).unwrap());
    })
}

// Native-size crop of the receiving edge of a wide desktop at maximum throw speed.
fn stardust(path: &Path, pip: &Sprite) -> Result<()> {
    let mut scene = Scene::new(Desktop::new([[0, 0, 3840, 1080]])?);
    scene.set_screen_edges(ScreenEdges::WrapSides);
    scene.set_gravity(Gravity::Off);
    let mut sky = Canvas(RgbaImage::new(960, 220));
    sky.rect(0, 0, 960, 110, 0xf5f6f8);
    sky.rect(0, 110, 960, 110, 0x20232c);
    for y in [38, 148] {
        let id = scene.add(pip, (3560, y), None, None);
        let (body, desktop) = scene.input(id).unwrap();
        body.press((3560, y), Duration::ZERO);
        body.release((3660, y), desktop, Duration::from_millis(40));
    }
    render_on(path, &sky, 108, |frame, _, now| {
        scene.advance_local(now, true);
        frame.draw(&scene);
    })
}

// Two neighbours in the five-desktop ring. Pause over the taskbar before
// releasing Pip, then flick him back up after he lands on the lower desktop.
fn taskbar(path: &Path) -> Result<()> {
    use network::{ACCENTS, H, W, wallpaper};
    use sprites::Original;

    const BOTTOM: i32 = H + 23;
    let mut net = sprites::Network::default();
    let mut peers = Vec::new();
    for _ in 0..5 {
        let peer = net.join(Desktop::from_displays([([0, 0, W, BOTTOM], H)])?);
        net.scene_mut(peer).unwrap().set_screen_edges(ScreenEdges::WrapSides);
        peers.push(peer);
    }
    let pip = Original::Pip.load()?;
    let start = (W / 2 - pip.dimensions().0 as i32 / 2, H - pip.dimensions().1 as i32);
    let mut actor = (peers[0], net.scene_mut(peers[0]).unwrap().add(&pip, start, None, None));
    let panels = [0, 3].map(|i| {
        let mut panel = Canvas(RgbaImage::new(W as u32, BOTTOM as u32));
        image::imageops::replace(&mut panel.0, &wallpaper(i).0, 0, 0);
        panel.rect(0, H, W, BOTTOM - H, 0x302c52);
        panel.rect(0, H, W, 1, ACCENTS[i]);
        panel.text(10, H + 5, &format!("{:02}", i + 1), 2, ACCENTS[i]);
        for (j, color) in [MINT, GOLD, 0xf7a6b7].into_iter().enumerate() {
            panel.rect(W / 2 - 22 + 17 * j as i32, H + 7, 10, 10, color);
        }
        (i, panel)
    });
    let stride = BOTTOM + 17;
    let mut sky = Canvas(RgbaImage::new((W + 16) as u32, (2 * stride + 8) as u32));
    sky.rect(0, 0, W + 16, 2 * stride + 8, 0x12122c);
    render_on(path, &sky, 134, |frame, tick, now| {
        for crossing in net.advance(now) {
            actor = crossing.to;
        }
        let pointer = match tick {
            14..=38 => Some((0, 116 - (tick - 14).min(7) * 3 + (tick - 21).clamp(0, 10) * 3, 14, 38)),
            75..=85 => Some((3, 116 - (tick - 82).max(0) * 26, 75, 85)),
            _ => None,
        };
        if let Some((i, y, press, release)) = pointer {
            assert_eq!(actor.0, peers[i]);
            let (body, desktop) = net.scene_mut(actor.0).unwrap().input(actor.1).unwrap();
            let point = (W / 2, y);
            if tick == press {
                body.press(point, now);
            } else if tick == release {
                body.release(point, desktop, now);
            } else {
                body.drag(point, desktop, now);
            }
        }
        for (row, (i, wallpaper)) in panels.iter().enumerate() {
            let y = 8 + row as i32 * stride;
            let mut panel = Canvas(wallpaper.0.clone());
            panel.draw(net.scene(peers[*i]).unwrap());
            image::imageops::replace(&mut frame.0, &panel.0, 8, y.into());
            if let Some((at, py, _, release)) = pointer
                && at == *i
            {
                frame.pointer(8 + W / 2, y + py, tick < release);
            }
        }
    })
}

fn connected(path: &Path) -> Result<()> {
    let mut net = sprites::Network::default();
    let mut screens = Vec::new();
    for i in 0..5 {
        let peer = net.join(network::desktop(i)?);
        let screen = network::Screen::new(i, net.scene_mut(peer).unwrap())?;
        screens.push((peer, screen));
    }
    network::record(path, |step| {
        let time = Duration::from_millis(step as u64 * 40);
        let index = |peer| screens.iter().position(|(p, _)| *p == peer).unwrap();
        let mut snapshot = network::Snapshot::default();
        for event in net.advance(time) {
            snapshot.crossing = Some((index(event.from.0), index(event.to.0)));
        }
        for (peer, screen) in &screens {
            if let Some(panel) = screen.frame(net.scene_mut(*peer).unwrap(), step, false) {
                snapshot.panels.push(panel);
            }
        }
        Ok(snapshot)
    })
}

fn main() -> Result<()> {
    let folder = std::env::args_os().nth(1).context("pass an output directory")?;
    let folder = Path::new(&folder);
    if std::env::args_os().nth(2).is_some_and(|mode| mode == "--friends") {
        return friends::record(folder);
    }
    visitors(&folder.join("Visitors.gif"))?;
    taskbar(&folder.join("Taskbar.gif"))?;
    connected(&folder.join("Network.gif"))?;
    let pip = Sprite::load("examples/pip.spr")?;
    let star = Sprite::load("examples/glint.spr")?;
    let wisp = Sprite::load("examples/wisp.spr")?;
    stardust(&folder.join("Stardust.gif"), &pip)?;
    encore(&folder.join("Encore.gif"), &pip, &star, &wisp)?;
    ledges(&folder.join("Ledges.gif"), &pip, &star)?;
    controls(&folder.join("Controls.gif"), &pip, &star)?;
    stacks(&folder.join("Stacks.gif"), &pip)?;
    wrap(&folder.join("Wrap.gif"), &pip, &star)?;
    mouse(&folder.join("Mouse.gif"), &pip, &wisp)?;
    visits(&folder.join("Visits.gif"), &pip, &star, &wisp)?;
    wave(&folder.join("Wave.gif"), &pip, &star)?;
    play(&folder.join("Play.gif"), &pip, &star, &wisp)
}
