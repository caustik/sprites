//! Opt-in compatibility pass. The private assets stay outside the checkout.

mod common;

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sprites::{Desktop, Facing, Gravity, Scene, ScreenEdges, Sprite, State};

// Follow the actual frame deadlines, including GIF timing and one-shot endings.
fn check_playback(sprite: &Sprite) -> usize {
    use State::*;
    let mut frames = 0;
    let poses = [Facing::Left, Facing::Right]
        .into_iter()
        .flat_map(|side| [Stand(side), Walk(side), Run(side), Fly(side), Jump(side), Destroy(side)]);
    for state in std::iter::once(Default).chain(poses) {
        let player = sprite.play(state);
        let first = player.sample(Duration::ZERO).unwrap().image;
        let mut time = Duration::ZERO;
        let mut count = 0;
        while let Some(sample) = player.sample(time) {
            if count > 0 && Arc::ptr_eq(&sample.image, &first) {
                break;
            }
            assert_eq!(sample.image.dimensions(), sprite.dimensions());
            count += 1;
            assert!(count <= 4096, "{state:?} did not loop or end");
            let Some(remaining) = sample.remaining else { break };
            assert!(!remaining.is_zero());
            time += remaining;
            let last = player.sample(time - Duration::from_nanos(1)).unwrap();
            assert!(Arc::ptr_eq(&sample.image, &last.image));
            assert_eq!(last.remaining, Some(Duration::from_nanos(1)));
        }
        frames += count;
    }
    frames
}

fn find_definitions(dir: &Path, paths: &mut Vec<std::path::PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            find_definitions(&path, paths)?;
        } else if kind.is_file() && matches!(path.extension().and_then(|ext| ext.to_str()), Some("spr" | "spi")) {
            paths.push(path);
        }
    }
    Ok(())
}

#[test]
fn local_packs() {
    let Some(root) = common::local_path("SPRITES_CORPUS") else {
        return;
    };
    let mut paths = Vec::new();
    find_definitions(&root, &mut paths).unwrap();
    paths.sort();
    assert!(!paths.is_empty(), "no sprite definitions found");
    let mut loaded = 0;
    let mut credits = 0;
    let mut frames = 0;
    let mut missing = 0;
    let mut cast = Scene::new(Desktop::new([[-1920, 0, 0, 1080], [0, 0, 1920, 1080]]).unwrap());
    let mut guests = 0;
    for path in &paths {
        match Sprite::load(path) {
            Ok(sprite) => {
                credits += sprite.credits().len();
                if path.extension().is_some_and(|ext| ext == "spr") && cast.can_add(1) {
                    let position = (-1830 + (guests % 16) * 230, 32 + (guests / 16) * 94);
                    cast.add(&sprite, position, None, Some(guests as u64 + 1));
                    guests += 1;
                }
                let still = sprite.thumbnail(u32::MAX).expect("no visible thumbnail");
                assert!(still.pixels().any(|p| p[3] != 0));
                let edge = still.width().max(still.height());
                assert_eq!(sprite.thumbnail(edge).unwrap(), still);
                frames += check_playback(&sprite);
                // Exercise the same motion, finish and child paths as the desktop, entirely in memory.
                let mut scene = Scene::new(Desktop::new([[0, 0, 1920, 1080]]).unwrap());
                let id = scene.add(&sprite, (400, 120), None, Some(7));
                // Drop onto a second instance so real masks and legacy fixtures reach the contact solver.
                scene.add(&sprite, (400, 720), None, None);
                for time in (0..4800).step_by(40) {
                    scene.advance(Duration::from_millis(time));
                    match time {
                        1800 => {
                            scene.set_screen_edges(ScreenEdges::Wrap);
                            scene.set_gravity(Gravity::Mouse);
                            scene.set_cursor(Some((800, 360)));
                        }
                        2400 => scene.set_gravity(Gravity::Off),
                        3000 => scene.destroy(id),
                        _ => {}
                    }
                    for (_, _, sample) in scene.frames() {
                        assert!(sample.image.width() > 0 && sample.image.height() > 0);
                    }
                }
                loaded += 1;
            }
            Err(error) if error.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == ErrorKind::NotFound) => {
                eprintln!("missing asset: {error:#}");
                missing += 1;
            }
            Err(error) => eprintln!("{error:#}"),
        }
    }
    println!("{} definitions, {loaded} loaded, {missing} missing assets, {credits} credits, {frames} frame samples", paths.len());
    assert!(loaded > 0);
    assert_eq!(loaded + missing, paths.len(), "one or more packs failed to decode");

    // Run mixed fixtures, animated masks, collectors and effects together.
    // Only counts and elapsed time are reported. No private frames are written.
    let start = Instant::now();
    let mut trace = 0u64;
    for frame in 1..=375 {
        match frame {
            100 => cast.set_screen_edges(ScreenEdges::WrapSides),
            150 => cast.set_gravity(Gravity::Mouse),
            250 => cast.set_gravity(Gravity::On),
            _ => {}
        }
        if cast.needs_cursor() {
            cast.set_cursor(Some((0, 420)));
        }
        cast.advance(Duration::from_millis(frame * 16));
        for (_, (x, y), sample) in cast.frames() {
            assert!(sample.image.width() > 0 && sample.image.height() > 0);
            trace = trace.rotate_left(7) ^ ((x as u32 as u64) << 32 | y as u32 as u64);
        }
    }
    println!("mixed: {guests} characters, 375 frames in {:?}, position trace {trace:x}", start.elapsed());
}
