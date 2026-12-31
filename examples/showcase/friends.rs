//! Film each local pack on its own and in a scene with Pip.

use super::{Canvas, FLOOR, GOLD, INK, MINT, layout, render, render_on};
use anyhow::Result;
use image::RgbaImage;
use sprites::{Controls, Desktop, Id, Scene, Sprite, Window};
use std::path::Path;

fn load(name: &str) -> Result<Sprite> {
    Sprite::load(Path::new("examples/friends").join(format!("{name}.spr")))
}

fn portrait(folder: &Path, name: &str, sprite: &Sprite, accent: u32) -> Result<()> {
    let mut sky = Canvas(RgbaImage::new(176, 132));
    sky.rect(0, 0, 176, 132, INK);
    for (i, color) in [0x29274d, 0x342e5a, 0x453968, 0x54467c, 0x715577].into_iter().enumerate() {
        sky.rect(3, 3 + i as i32 * 20, 170, 20, color);
    }
    for j in 0..46 {
        sky.rect(6 + j * 23 % 163, 6 + j * j * 7 % 87, 1, 1, if j % 4 == 0 { GOLD } else { 0x857da7 });
    }
    sky.rect(3, 101, 170, 2, accent);
    sky.rect(3, 103, 170, 3, 0x453768);
    sky.text(89 - 6 * name.len() as i32, 112, &name.to_ascii_uppercase(), 2, accent);
    let mut scene = Scene::new(Desktop::new([[4, 4, 172, 101]])?);
    let id = scene.add(sprite, (66 - sprite.dimensions().0 as i32 / 2, 28), None, None);
    render_on(&folder.join(format!("{name}.gif")), &sky, 182, |frame, tick, now| {
        scene.advance(now);
        if tick == 151 {
            scene.destroy(id);
        } else if tick < 151 {
            let keys = Controls {
                right: (86..98).contains(&tick),
                left: (115..127).contains(&tick),
                jump: tick == 114,
                down: (88..93).contains(&tick),
                up: (115..120).contains(&tick),
            };
            scene.control(Some((id, keys)));
        }
        frame.draw(&scene);
    })
}

fn on(scene: &mut Scene, sprite: &Sprite, x: i32, floor: i32) -> Id {
    scene.add(sprite, (x, floor - sprite.dimensions().1 as i32), None, None)
}

fn neighbours(path: &Path, pip: &Sprite, [moss, soot, bee, robot]: &[Sprite; 4]) -> Result<()> {
    let ledge = |x| Window { id: 2, solid: true, bounds: [x, 144, x + 186, 228] };
    let player = Window { id: 1, solid: true, bounds: [271, 110, 453, 199] };
    let mut scene = Scene::new(layout(&[ledge(20), player]));
    let turtle = on(&mut scene, moss, 62, 144);
    let fox = on(&mut scene, pip, 65, 144 - moss.dimensions().1 as i32);
    on(&mut scene, soot, 350, 110);
    scene.add(bee, (202, 42), None, Some(5));
    let tin = on(&mut scene, robot, 222, FLOOR);
    render(path, 210, |frame, tick, now| {
        scene.advance(now);
        let walk = |id| Some((id, Controls { right: true, ..Controls::default() }));
        scene.control(match tick {
            18..=64 => walk(turtle),
            84..=112 => walk(fox),
            125..=161 => walk(tin),
            _ => None,
        });
        let shift = ((tick - 70) * 6).clamp(0, 122) - ((tick - 157) * 6).clamp(0, 122);
        let garden = ledge(20 - shift);
        scene.relayout(layout(&[garden, player]));
        frame.window(garden, tick);
        frame.window(player, tick);
        frame.draw(&scene);
        if (62..=185).contains(&tick) {
            frame.pointer(garden.bounds[0] + 159, 152, (70..92).contains(&tick) || (157..179).contains(&tick));
        }
    })
}

fn trouble(path: &Path, pip: &Sprite, [pogo, puddle, tumble, peep]: &[Sprite; 4]) -> Result<()> {
    let ledge = |x| Window { id: 1, solid: true, bounds: [x, 115, x + 186, 203] };
    let mut scene = Scene::new(layout(&[ledge(253)]));
    let frog = on(&mut scene, pogo, 45, FLOOR);
    scene.add(pip, (48, 34), None, None);
    let drop = on(&mut scene, puddle, 360, FLOOR);
    let acorn = on(&mut scene, tumble, 356, 115);
    let chick = on(&mut scene, peep, 161, FLOOR);
    render(path, 212, |frame, tick, now| {
        scene.advance(now);
        // Toss the passenger, then let the window slip out from under Tumble.
        let (who, direction) = match tick {
            0..=52 => (frog, 0),
            53..=82 => (chick, i32::from(tick < 68)),
            83..=135 => (drop, 0),
            136..=174 => (acorn, -i32::from(tick < 149)),
            _ => (frog, i32::from(tick < 195)),
        };
        scene.control(Some((
            who,
            Controls { jump: [30, 55, 108, 138, 177].contains(&tick), right: direction > 0, left: direction < 0, ..Controls::default() },
        )));
        let slide = ((tick - 65) * 12).clamp(0, 193) - ((tick - 174) * 10).clamp(0, 193);
        let player = ledge(253 + slide);
        scene.relayout(layout(&[player]));
        frame.window(player, tick);
        frame.draw(&scene);
        if (57..=90).contains(&tick) || (165..=203).contains(&tick) {
            frame.pointer(player.bounds[0] + 28, 123, (65..82).contains(&tick) || (174..194).contains(&tick));
        }
    })
}

fn midnight(path: &Path, pip: &Sprite, [fig, wick, ember, luna]: &[Sprite; 4]) -> Result<()> {
    let star = Sprite::load("examples/glint.spr")?;
    let hill = Window { id: 2, solid: true, bounds: [148, 136, 333, 220] };
    let mut scene = Scene::new(layout(&[hill]));
    let dragon = on(&mut scene, ember, 255, 136);
    let fox = on(&mut scene, pip, 162, 136);
    scene.add(fig, (38, 61), None, Some(84));
    scene.add(luna, (374, 111), None, Some(21));
    let candle = scene.add(wick, (194, 42), None, None);
    render(path, 215, |frame, tick, now| {
        scene.advance(now);
        // Wick leads a little procession. Drop a star over Ember on the way by.
        match tick {
            0..=53 => {
                scene.control(Some((
                    candle,
                    Controls {
                        right: (16..29).contains(&tick),
                        up: (8..16).contains(&tick),
                        down: (35..44).contains(&tick),
                        ..Controls::default()
                    },
                )));
                if tick == 29 {
                    scene.add(&star, (262, 5), None, None);
                }
            }
            54..=95 => scene.control(Some((dragon, Controls { jump: tick == 62, right: tick < 71, ..Controls::default() }))),
            96..=149 => scene.control(Some((fox, Controls { right: tick < 128, jump: tick == 102, ..Controls::default() }))),
            150..=178 => scene.control(Some((candle, Controls { left: tick < 165, down: tick > 166, ..Controls::default() }))),
            179 => {
                scene.destroy(candle);
            }
            _ => {}
        }
        frame.window(hill, tick);
        frame.draw(&scene);
    })
}

fn arcade(path: &Path, pip: &Sprite, [button, orbit, reel, biscuit]: &[Sprite; 4]) -> Result<()> {
    let player = |y| Window { id: 1, solid: true, bounds: [149, y, 331, y + 88] };
    let mut scene = Scene::new(layout(&[player(142)]));
    let knight = on(&mut scene, button, 14, FLOOR);
    let dog = on(&mut scene, biscuit, 418, FLOOR);
    let tape = on(&mut scene, reel, 170, 142);
    let fox = on(&mut scene, pip, 264, 142);
    scene.add(orbit, (342, 30), None, Some(18));
    render(path, 225, |frame, tick, now| {
        scene.advance(now);
        let (id, right, left) = match tick {
            0..=42 => (knight, (12..32).contains(&tick), false),
            43..=83 => (dog, false, (47..69).contains(&tick)),
            84..=115 => (tape, (85..100).contains(&tick), false),
            116..=146 => (fox, true, false),
            147..=183 => (knight, false, (149..163).contains(&tick)),
            _ => (dog, false, tick < 204),
        };
        let jump = [20, 54, 87, 119, 151, 185].contains(&tick);
        scene.control(Some((id, Controls { right, left, jump, ..Controls::default() })));
        // Lift the record player on the beat, then let the dancers drop.
        let beat = tick % 75;
        let lift = (beat - 16).clamp(0, 12) * 4 - (beat - 43).clamp(0, 4) * 12;
        let stage = player(142 - lift);
        scene.relayout(layout(&[stage]));
        frame.window(stage, tick);
        frame.draw(&scene);
        if (11..=50).contains(&beat) {
            frame.pointer(226, 150 - lift, (16..47).contains(&beat));
        }
    })
}

// Let the same autonomous decisions that drive the desktop direct the entire scene.
fn encounters(path: &Path) -> Result<()> {
    use sprites::Original::*;

    let song = Window { id: 1, solid: true, bounds: [14, 126, 196, 214] };
    let shore = Window { id: 2, solid: true, bounds: [281, 112, 464, 196] };
    let mut scene = Scene::new(layout(&[song, shore]));
    for (who, x, bottom, seed) in
        [(Pip, 34, 126, 3), (Bumble, 140, 51, 7), (Moss, 319, 112, 3), (Soot, 385, 112, 2), (Pogo, 213, FLOOR, 2), (Peep, 217, 144, 8)]
    {
        let sprite = who.load()?;
        scene.add(&sprite, (x, bottom - sprite.dimensions().1 as i32), None, Some(seed));
    }
    render(path, 214, |frame, tick, now| {
        scene.advance(now);
        frame.window(song, tick);
        frame.window(shore, tick);
        frame.draw(&scene);
    })
}

pub(super) fn record(folder: &Path) -> Result<()> {
    encounters(&folder.join("Encounters.gif"))?;
    let pip = Sprite::load("examples/pip.spr")?;
    let group = |names: [&str; 4], accent| -> Result<[Sprite; 4]> {
        let [a, b, c, d] = names.map(load);
        let cast = [a?, b?, c?, d?];
        for (name, sprite) in names.iter().zip(&cast) {
            portrait(folder, name, sprite, accent)?;
        }
        Ok(cast)
    };
    let garden = group(["Moss", "Soot", "Bumble", "Rivet"], MINT)?;
    neighbours(&folder.join("Neighbours.gif"), &pip, &garden)?;
    let games = group(["Pogo", "Puddle", "Tumble", "Peep"], GOLD)?;
    trouble(&folder.join("Trouble.gif"), &pip, &games)?;
    let night = group(["Fig", "Wick", "Ember", "Luna"], 0xcab6ff)?;
    midnight(&folder.join("Midnight.gif"), &pip, &night)?;
    let toys = group(["Sir Button", "Orbit", "Reel", "Biscuit"], 0xff9c98)?;
    arcade(&folder.join("Arcade.gif"), &pip, &toys)
}
