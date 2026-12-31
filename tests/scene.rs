use std::time::Duration;

use sprites::{Action, Controls, Desktop, Gravity, Id, Scene, Sprite, State, Window};

fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

fn scene() -> Scene {
    Scene::new(Desktop::new([[0, 0, 1400, 400]]).unwrap())
}

fn run(scene: &mut Scene, from: u64, to: u64) {
    for time in (from..to).step_by(25) {
        scene.advance(ms(time));
    }
    scene.advance(ms(to));
}

// Measure the visible gap in shared columns (or shared rows for a side contact).
// Negative means the artwork interpenetrates. A missing gap means no shared line.
fn gap(world: &Scene, first: Id, second: Id, vertical: bool) -> Option<i32> {
    let edge = |id, high: bool| {
        let (_, (x, y), sample) = world.frames().find(|(actor, _, _)| *actor == id).unwrap();
        let mut lines = std::collections::BTreeMap::<i32, i32>::new();
        for (i, j, pixel) in sample.image.enumerate_pixels() {
            if pixel[3] != 0 {
                let (x, y) = (x + i as i32, y + j as i32);
                let (line, offset) = if vertical { (x, y) } else { (y, x) };
                let value = lines.entry(line).or_insert(offset);
                *value = if high { (*value).max(offset) } else { (*value).min(offset) };
            }
        }
        lines
    };
    let near = edge(first, true);
    let far = edge(second, false);
    near.iter().filter_map(|(line, start)| far.get(line).map(|end| end - start - 1)).min()
}

fn check_passenger(world: &Scene, rider: Id, base: Id, time: u64) {
    let distance = gap(world, rider, base, true).expect("still above the perch");
    assert!(distance >= 0, "overlap at {time} ms: {distance}");
    if world.available(rider, Action::Jump) {
        assert!(distance <= 1, "unsupported at {time} ms: {distance}");
    }
    assert!(matches!(world.get(rider).unwrap().pose(), State::Stand(_)));
}

fn fixture(flags: &str) -> Sprite {
    let definition = format!(
        r#"{{"SPRITE_META_DATA":{{"flags":[{flags}]}},"SPRITE_STATE_DEFAULT":{{"uri":"pip.png","cropX":"20","cropY":"17","cropW":"4","cropH":"4"}}}}"#
    );
    Sprite::from_bytes(definition.as_bytes(), |_| Ok(include_bytes!("../examples/pip.png").to_vec())).unwrap()
}

#[test]
fn a_fast_throw_transfers_momentum_and_matches_across_refresh_rates() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let trajectory = |interval| {
        let mut world = scene();
        let first = world.add(&sprite, (10, 367), None, None);
        let second = world.add(&sprite, (190, 367), None, None);
        let (actor, desk) = world.input(first).unwrap();
        actor.press((20, 377), ms(0));
        actor.release((80, 377), desk, ms(40));
        for t in (40..1400).step_by(interval) {
            world.advance(ms(t));
            assert!(world.get(first).unwrap().position().0 < world.get(second).unwrap().position().0);
            let distance = gap(&world, first, second, false);
            assert!(distance.is_none_or(|d| d >= 0), "side overlap at {t} ms: {distance:?}");
        }
        world.advance(ms(1400));
        let a = world.get(first).unwrap().position();
        let b = world.get(second).unwrap().position();
        assert!(a.0 > 100 && b.0 > 450);
        (a, b)
    };
    assert_eq!(trajectory(8), trajectory(33));
}

#[test]
fn one_sprite_can_rest_on_another_then_fall_when_it_leaves() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut world = scene();
    let low = world.add(&sprite, (340, 367), None, None);
    let high = world.add(&sprite, (340, 50), None, None);
    run(&mut world, 0, 1800);
    let actor = world.get(high).unwrap();
    assert_eq!(actor.position().0, 340);
    assert!(gap(&world, high, low, true).is_some_and(|d| (0..=1).contains(&d)));
    assert!(matches!(actor.pose(), State::Stand(_)));
    assert!(world.frames().all(|(_, _, frame)| frame.remaining.unwrap() > ms(8)));
    world.remove(low);
    world.advance(ms(1808));
    assert!(matches!(world.get(high).unwrap().pose(), State::Jump(_)));
    run(&mut world, 1808, 2800);
    assert_eq!(world.get(high).unwrap().position(), (340, 367));
}

#[test]
fn partial_overhangs_land_on_the_visible_surface_and_empty_corners_fall_past() {
    let pack = Sprite::load("examples/pip.spr").unwrap();
    for dx in [0, -20, 20, 35] {
        let mut world = scene();
        let high = world.add(&pack, (340 + dx, 50), None, None);
        let low = world.add(&pack, (340, 367), None, None);
        run(&mut world, 0, 1500);
        let settled = world.get(high).unwrap().position();
        assert!(world.available(high, Action::Jump));
        for time in (1504..5500).step_by(8) {
            world.advance(ms(time));
            let (x, y) = world.get(high).unwrap().position();
            assert_eq!(x, 340 + dx);
            if dx == 35 {
                assert_eq!(y, 367);
                assert_eq!(gap(&world, high, low, true), None);
            } else {
                check_passenger(&world, high, low, time);
                if dx == 0 {
                    assert_eq!(y, settled.1, "an idle animation must not bounce the stack");
                }
            }
        }
    }
}

#[test]
fn an_idle_gap_cannot_move_an_overhanging_passenger_without_gravity() {
    let pip = Sprite::load("examples/pip.spr").unwrap();
    let mut world = scene();
    let high = world.add(&pip, (320, 50), None, None);
    let low = world.add(&pip, (340, 367), None, None);
    run(&mut world, 0, 1600);
    world.set_gravity(Gravity::Off);
    let start = world.get(high).unwrap().position();
    let mut released = false;
    for time in (1608..2700).step_by(8) {
        world.advance(ms(time));
        assert_eq!(world.get(high).unwrap().position(), start);
        check_passenger(&world, high, low, time);
        released |= !world.available(high, Action::Jump);
    }
    assert!(released);
    world.set_gravity(Gravity::On);
    run(&mut world, 2700, 2800);
    assert!(world.get(high).unwrap().position().1 > start.1);
    assert!(world.available(high, Action::Jump));
}

#[test]
fn stacks_settle_in_either_creation_order_and_wake_when_the_base_leaves() {
    let pack = Sprite::load("examples/pip.spr").unwrap();
    for reverse in [false, true] {
        let mut world = scene();
        let mut heights = [367, 240, 90];
        if reverse {
            heights.reverse();
        }
        let mut ids = heights.map(|y| world.add(&pack, (450, y), None, None));
        if reverse {
            ids.reverse();
        }
        let [low, middle, high] = ids;
        run(&mut world, 0, 2200);
        let settled = ids.map(|id| world.get(id).unwrap().position());
        for t in (2208..5300).step_by(16) {
            world.advance(ms(t));
            assert_eq!(ids.map(|id| world.get(id).unwrap().position()), settled);
            for (a, b) in [(middle, low), (high, middle)] {
                assert!(matches!(gap(&world, a, b, true), Some(0 | 1)));
            }
        }
        world.remove(low);
        run(&mut world, 5300, 7400);
        assert_eq!(world.get(middle).unwrap().position(), (450, 367));
        assert!(matches!(gap(&world, high, middle, true), Some(0 | 1)));
    }
}

#[test]
fn pip_lands_on_a_shell_or_a_frog_and_falls_when_they_walk_away() {
    let pip = Sprite::load("examples/pip.spr").unwrap();
    for name in ["Moss", "Pogo"] {
        let base = Sprite::load(format!("examples/friends/{name}.spr")).unwrap();
        let mut world = scene();
        let low = world.add(&base, (340, 400 - base.dimensions().1 as i32), None, None);
        let high = world.add(&pip, (344, 90), None, None);
        run(&mut world, 0, 1200);
        // A retreating outline releases Pip until his feet reach it again.
        assert!(world.available(high, Action::Jump), "{name}");
        let mut fell = false;
        for time in (1200..4000).step_by(8) {
            world.advance(ms(time));
            check_passenger(&world, high, low, time);
            fell |= !world.available(high, Action::Jump);
        }
        assert!(fell && world.available(high, Action::Jump), "{name}");
        world.control(Some((low, Controls { right: true, ..Default::default() })));
        run(&mut world, 4000, 5800);
        assert_eq!(world.get(high).unwrap().position().1, 400 - pip.dimensions().1 as i32, "{name}");
        assert!(gap(&world, high, low, true).is_none());
    }
}

#[test]
fn a_jumping_pip_still_tosses_the_pip_on_his_head() {
    let pack = Sprite::load("examples/pip.spr").unwrap();
    let mut world = scene();
    let low = world.add(&pack, (450, 367), None, None);
    let high = world.add(&pack, (450, 150), None, None);
    run(&mut world, 0, 2000);
    assert!(matches!(gap(&world, high, low, true), Some(0 | 1)));
    world.perform(low, Action::Jump);
    run(&mut world, 2000, 2200);
    assert!(gap(&world, high, low, true).unwrap() > 15);
    run(&mut world, 2200, 4000);
    assert!(matches!(gap(&world, high, low, true), Some(0 | 1)));
}

#[test]
fn keyboard_lift_and_jump_can_leave_a_stack() {
    let pack = Sprite::load("examples/pip.spr").unwrap();
    for (up, offset) in [(true, 0), (false, 0), (true, -20), (false, -20)] {
        let mut world = scene();
        world.add(&pack, (340, 367), None, None);
        let high = world.add(&pack, (340 + offset, 70), None, None);
        run(&mut world, 0, 2000);
        assert!(world.available(high, Action::Jump));
        world.control(Some((high, Controls { up, jump: !up, ..Default::default() })));
        run(&mut world, 2000, 2200);
        assert!(world.get(high).unwrap().position().1 < 320, "lift {up}, offset {offset}");
        world.control(None);
        run(&mut world, 2200, 4000);
        assert!(world.available(high, Action::Jump));
    }
}

#[test]
fn tiny_items_are_collected_even_when_crossed_in_one_step_and_can_opt_out() {
    let collector = fixture(r#""isCollector""#);
    for (flags, collect) in [(r#""isItem""#, true), (r#""isItem","disableSpriteCollide""#, false)] {
        let item = fixture(flags);
        let mut world = scene();
        let item_id = world.add(&item, (121, 396), None, None);
        let actor = world.add(&collector, (10, 396), None, None);
        let (body, desktop) = world.input(actor).unwrap();
        body.press((10, 396), ms(0));
        body.release((110, 396), desktop, ms(1));
        world.advance(ms(20));
        assert_eq!(world.get(item_id).is_none(), collect);
        assert!(world.get(actor).unwrap().position().0 > 125);
    }
}

#[test]
fn overlapping_releases_separate_even_in_a_corner_but_previews_stay_put() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut world = scene();
    let a = world.add(&sprite, (0, 367), None, None);
    let b = world.add(&sprite, (0, 367), None, None);
    let preview = world.add(&sprite, (0, 367), Some(State::Default), None);
    world.advance(ms(10));
    assert_eq!(world.get(a).unwrap().position(), (0, 367));
    assert_eq!(world.get(b).unwrap().position().1, 367);
    assert_eq!(gap(&world, a, b, false), Some(0));
    assert_eq!(world.get(preview).unwrap().position(), (0, 367));
}

#[test]
fn remove_type_uses_the_loaded_definition_across_collections_and_repeated_launches() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("Fox.spr");
    let other = home.path().join("West/Fox.spr");
    std::fs::create_dir(other.parent().unwrap()).unwrap();
    for file in [&path, &other] {
        std::fs::write(file, include_bytes!("../examples/pip.spr")).unwrap();
        for asset in ["pip.png", "lights.png", "wish.spi"] {
            std::fs::copy(std::path::Path::new("examples").join(asset), file.with_file_name(asset)).unwrap();
        }
    }
    let mut world = scene();
    let first = world.add(&Sprite::load_from_collection(&path, "East").unwrap(), (10, 10), None, None);
    let alias = home.path().join("West/../Fox.spr");
    let again = world.add(&Sprite::load(alias).unwrap(), (200, 10), None, None);
    let survivor = world.add(&Sprite::load(&other).unwrap(), (900, 10), None, None);
    world.perform(first, Action::Duplicate(5));
    world.perform(again, Action::Physics);
    assert_eq!(world.count_type(first), 7);
    assert_eq!(world.count_type(survivor), 1);
    world.destroy(first);
    drop(home);
    world.remove_type(again);
    assert_eq!(world.count_type(first), 0);
    world.remove_type(first);
    world.advance(ms(1000));
    assert_eq!(world.frames().map(|f| f.0).collect::<Vec<_>>(), [survivor]);
}

#[test]
fn a_spawn_uses_its_own_file_and_credits_and_keeps_the_inviting_collection() {
    let home = tempfile::tempdir().unwrap();
    let parent = home.path().join("root.spr");
    let child = home.path().join("effects/child.spi");
    std::fs::create_dir(child.parent().unwrap()).unwrap();
    std::fs::write(
        &parent,
        br#"{
        "SPRITE_META_DATA":{"credits":[{"description":"Parent"}],"spawn":[{"uri":"effects/child.spi"}]},
        "SPRITE_STATE_DEFAULT":{"uri":"effects/lights.png"}
    }"#,
    )
    .unwrap();
    std::fs::write(
        &child,
        br#"{
        "SPRITE_META_DATA":{"credits":[{"description":"Effect"}]},
        "SPRITE_STATE_DEFAULT":{"uri":"lights.png"}
    }"#,
    )
    .unwrap();
    std::fs::write(child.with_file_name("lights.png"), include_bytes!("../examples/lights.png")).unwrap();
    let mut world = scene();
    let parent = Sprite::load_from_collection(&parent, "Garden").unwrap();
    let id = world.add(&parent, (80, 80), None, None);
    let direct = world.add(&Sprite::load(&child).unwrap(), (400, 80), None, None);
    assert_eq!(world.count_type(id), 1);
    world.destroy(id);
    world.advance(ms(0));
    let spawned = world.frames().last().unwrap().0;
    let sprite = world.get(spawned).unwrap().sprite();
    assert_eq!(sprite.collection(), Some("Garden"));
    assert_eq!(sprite.credits()[0].description, "Effect");
    assert_eq!(world.count_type(direct), 2);
    world.remove_type(spawned);
    assert_eq!(world.frames().count(), 0);
}

#[test]
fn unnamed_in_memory_sprites_only_group_with_their_own_copies() {
    let load =
        || Sprite::from_bytes(include_bytes!("../examples/wisp.spr"), |_| Ok(include_bytes!("../examples/lights.png").to_vec())).unwrap();
    let mut world = scene();
    let one = world.add(&load(), (10, 20), None, None);
    let other = world.add(&load(), (300, 20), None, None);
    world.perform(one, Action::Duplicate(1));
    assert_eq!(world.count_type(one), 2);
    world.remove_type(one);
    assert_eq!(world.count_type(other), 1);
}

#[test]
fn lowering_the_sprite_limit_only_restricts_future_groups() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut world = scene();
    let id = world.add(&sprite, (10, 20), None, None);
    world.set_sprite_limit(5);
    world.perform(id, Action::Duplicate(5));
    assert_eq!(world.frames().count(), 1);
    world.perform(id, Action::Duplicate(4));
    world.set_sprite_limit(2);
    assert_eq!(world.frames().count(), 5);
    assert!(!world.can_add(1));
    let copies: Vec<_> = world.frames().skip(1).map(|(id, ..)| id).collect();
    for copy in copies {
        assert!(!world.available(id, Action::Duplicate(1)));
        world.remove(copy);
    }
    assert!(world.available(id, Action::Duplicate(1)));
    world.set_sprite_limit(usize::MAX);
    assert!(!world.can_add(Scene::MAX_CHARACTERS));
    world.set_sprite_limit(0);
    assert_eq!(world.sprite_limit(), 1);
}

#[test]
fn physics_pin_survives_drag_and_duplicates_have_independent_controls() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut world = scene();
    let first = world.add(&sprite, (40, 80), None, Some(9));
    world.perform(first, Action::Physics);
    assert!(!world.available(first, Action::Roam));
    let (body, desktop) = world.input(first).unwrap();
    body.press((50, 90), ms(0));
    body.release((210, 130), desktop, ms(30));
    world.advance(ms(30));
    world.perform(first, Action::Duplicate(5));
    assert_eq!(world.frames().count(), 6);
    assert!(world.frames().all(|(id, _, _)| !world.get(id).unwrap().physics()));
    let copy = world.frames().nth(1).unwrap().0;
    world.perform(copy, Action::Physics);
    world.perform(copy, Action::Roam);
    run(&mut world, 30, 2400);
    assert_eq!(world.get(first).unwrap().position(), (200, 120));
    assert_eq!(world.get(copy).unwrap().position().1, 367);
    assert!(world.get(first).unwrap().roaming());
    assert!(!world.get(copy).unwrap().roaming());
    assert!(!world.available(copy, Action::Duplicate(usize::MAX)));
    world.remove(copy);
    world.perform(copy, Action::Duplicate(1));
    assert_eq!(world.frames().count(), 5);
}

#[test]
fn manual_jump_returns_to_a_ledge_and_drop_through_skips_only_that_ledge() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let desktop = Desktop::new([[0, 0, 900, 600]]).unwrap().with_windows(vec![
        Window { id: 1, bounds: [30, 240, 500, 320], solid: true },
        Window { id: 2, bounds: [30, 440, 500, 550], solid: true },
    ]);
    let mut world = Scene::new(desktop);
    let pip = world.add(&sprite, (130, 207), None, None);
    world.perform(pip, Action::Jump);
    world.advance(ms(160));
    assert!(world.get(pip).unwrap().position().1 < 150);
    assert!(!world.available(pip, Action::DropThrough));
    run(&mut world, 160, 1400);
    assert_eq!(world.get(pip).unwrap().position(), (130, 207));
    world.perform(pip, Action::DropThrough);
    run(&mut world, 1400, 2400);
    assert_eq!(world.get(pip).unwrap().position(), (130, 407));
    world.destroy(pip);
    assert!(!world.available(pip, Action::Jump));
    run(&mut world, 2400, 3600);
    assert_eq!(world.frames().count(), 0);
}

#[test]
fn a_crowd_stays_reachable_and_can_settle_after_roaming() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut world = scene();
    let first = world.add(&sprite, (160, 40), None, Some(117));
    world.perform(first, Action::Duplicate(10));
    let ids: Vec<_> = world.frames().map(|(id, _, _)| id).collect();
    assert_eq!(ids.len(), 11);
    for time in (0..60_000).step_by(24) {
        world.advance(ms(time));
        for (_, (x, y), _) in world.frames() {
            assert!((0..=1362).contains(&x) && (0..=367).contains(&y), "escaped at {time}ms: {x}, {y}");
        }
    }
    for id in ids {
        world.perform(id, Action::Roam);
    }
    run(&mut world, 60_000, 63_000);
    let positions = |world: &Scene| world.frames().map(|(_, pos, _)| pos).collect::<Vec<_>>();
    let at_rest = positions(&world);
    assert_eq!(at_rest.len(), 11);
    run(&mut world, 63_000, 65_000);
    assert_eq!(at_rest, positions(&world));
}

#[test]
fn removing_a_display_keeps_pinned_and_live_characters_reachable_after_sleep() {
    let pip = Sprite::load("examples/pip.spr").unwrap();
    let main = [0, 0, 800, 600];
    let upper = [-100, -600, 700, 0];
    let mut world = Scene::new(Desktop::new([main, upper]).unwrap());
    let pinned = world.add(&pip, (80, -200), None, None);
    world.perform(pinned, Action::Physics);
    let falling = world.add(&pip, (320, -400), None, None);
    let fading = world.add(&pip, (600, 100), None, None);
    world.destroy(fading);

    world.relayout(Desktop::new([main]).unwrap());
    for (id, x) in [(pinned, 80), (falling, 320)] {
        assert_eq!(world.get(id).unwrap().position(), (x, 0));
    }
    assert!(world.get(fading).is_some());
    let morning = 8 * 60 * 60 * 1000;
    world.advance(ms(morning));
    assert!(world.get(fading).is_none());
    assert_eq!(world.frames().count(), 2, "the farewell effect should have expired too");
    assert!((1..500).contains(&world.get(falling).unwrap().position().1), "do not replay hours of missed steps");
    world.relayout(Desktop::new([main, upper]).unwrap());
    run(&mut world, morning, morning + 3000);
    assert_eq!(world.get(falling).unwrap().position(), (320, 600 - pip.dimensions().1 as i32));
    assert_eq!(world.get(pinned).unwrap().position(), (80, 0));
    assert!(!world.get(pinned).unwrap().physics());
}

#[test]
fn a_crowd_on_the_far_display_does_not_change_nearby_collisions() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let trajectory = |extras| {
        let right = 3800 + Scene::MAX_CHARACTERS as i32 * 40;
        let mut world = Scene::new(Desktop::new([[-1024, 0, right, 400]]).unwrap());
        for i in 0..extras {
            // Some of these actors share a column slot with the group near the origin.
            world.add(&sprite, (3800 + i * 40, 365), None, None);
        }
        let first = world.add(&sprite, (-234, 365), None, None);
        for i in 0..11 {
            world.add(&sprite, (-96 + (i % 6) * 29, 365 - (i / 6) * 32), None, None);
        }
        let (actor, desk) = world.input(first).unwrap();
        actor.press((-224, 375), ms(0));
        actor.release((-144, 375), desk, ms(40));
        let mut trace = Vec::new();
        for t in (40..1600).step_by(8) {
            world.advance(ms(t));
            trace.extend(world.frames().skip(extras as usize).map(|(_, pos, _)| pos));
        }
        trace
    };
    let nearby = trajectory(0);
    for extras in [127, Scene::MAX_CHARACTERS as i32 - 12] {
        assert_eq!(nearby, trajectory(extras));
    }
}

#[test]
fn a_full_cast_survives_a_monitor_change_and_releases_every_slot() {
    use sprites::{Gravity, ScreenEdges};
    use std::time::Instant;

    let displays = [[-1280, -180, 0, 844], [0, 0, 1920, 1080]];
    let desktop = |x| {
        Desktop::new(displays).unwrap().with_windows(vec![
            Window { id: 1, solid: true, bounds: [x, 360, x + 720, 780] },
            Window { id: 2, solid: true, bounds: [-1030, 530, 320, 800] },
        ])
    };
    let mut world = Scene::new(desktop(-200));
    let pip = Sprite::load("examples/pip.spr").unwrap();
    let count = Scene::MAX_CHARACTERS;
    let mut ids = Vec::new();
    for i in 0..count {
        let pos = (-1200 + (i % 64) as i32 * 47, 15 + (i / 64) as i32 * 46);
        ids.push(world.add(&pip, pos, None, Some(i as u64 + 17)));
    }
    assert!(!world.can_add(1));
    world.perform(ids[0], Action::Duplicate(1));
    // Repeat the same eight seconds of desktop events for an hour on one uninterrupted clock.
    let frames = if std::env::var_os("SPRITES_SOAK").is_some() { 3_600_000 / 16 } else { 500 };
    let start = Instant::now();
    let mut trace = 0u64;
    for frame in 1..=frames {
        let phase = (frame - 1) % 500 + 1;
        match phase {
            1 if frame > 1 => world.relayout(desktop(-200)),
            100 => world.set_screen_edges(ScreenEdges::WrapSides),
            200 => world.set_gravity(Gravity::Mouse),
            300 => {
                world.set_gravity(Gravity::On);
                world.set_screen_edges(ScreenEdges::Bounce);
                world.relayout(Desktop::new([displays[1]]).unwrap());
            }
            400 => world.control(Some((ids[0], Controls { right: true, jump: true, ..Default::default() }))),
            450 => world.control(None),
            _ => {}
        }
        if (110..180).contains(&phase) {
            world.relayout(desktop(-200 + (phase as i32 - 110) * 16));
        }
        if world.needs_cursor() {
            world.set_cursor(Some((640, 420)));
        }
        world.advance(ms(16 * frame));
        let mut visible = 0;
        for (id, (x, y), sample) in world.frames() {
            assert_eq!(id, ids[visible]);
            assert_eq!(sample.image.dimensions(), pip.dimensions());
            if phase >= 300 {
                assert!((0..=1920 - sample.image.width() as i32).contains(&x), "x={x} at frame {frame}");
                assert!((0..=1080 - sample.image.height() as i32).contains(&y), "y={y} at frame {frame}");
            }
            trace = trace.rotate_left(7) ^ ((x as u32 as u64) << 32 | y as u32 as u64);
            visible += 1;
        }
        assert_eq!(visible, count);
    }
    println!("crowd: {count} characters, {frames} frames in {:?}, position trace {trace:x}", start.elapsed());
    for id in ids {
        world.destroy(id);
    }
    run(&mut world, frames * 16, frames * 16 + 2000);
    assert_eq!(world.frames().count(), 0);
    assert!(world.can_add(count));
}
