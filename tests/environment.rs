use std::time::Duration;

use sprites::{Action, Controls, Desktop, Facing, Gravity, Id, Scene, ScreenEdges, Sprite, State, Window};

fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

fn desktop() -> Desktop {
    Desktop::new([[0, 0, 300, 200]]).unwrap()
}

fn coast(desktop: Desktop) -> Scene {
    let mut scene = Scene::new(desktop);
    scene.set_gravity(Gravity::Off);
    scene.set_screen_edges(ScreenEdges::Wrap);
    scene
}

// A 40-pixel flick in 40 ms travels exactly eight pixels per step.
fn flick(scene: &mut Scene, id: Id, delta: (i32, i32)) {
    let (actor, desktop) = scene.input(id).unwrap();
    let (x, y) = actor.position();
    actor.press((x, y), ms(0));
    actor.release((x + delta.0, y + delta.1), desktop, ms(40));
}

#[test]
fn display_refresh_interpolates_whole_pixels_without_changing_physics_or_pose_timing() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    for hz in [60, 120, 144, 240] {
        let mut scene = coast(desktop());
        let id = scene.add(&sprite, (30, 60), None, None);
        flick(&mut scene, id, (40, 0));
        for i in 0..=hz / 8 {
            let now = ms(48) + Duration::from_secs_f64(f64::from(i) / f64::from(hz));
            scene.advance(now);
            assert!(scene.in_motion());
            let (_, at, shown) = scene.display_frames(true).next().unwrap();
            let (_, exact, sample) = scene.frames().next().unwrap();
            assert_eq!(at, (30 + (now.as_secs_f64() * 1000.0).round() as i32 - 8, 60));
            assert_eq!(exact, (30 + now.as_millis() as i32 / 8 * 8, 60));
            assert_eq!(scene.get(id).unwrap().position(), exact);
            assert!(std::sync::Arc::ptr_eq(&shown.image, &sample.image));
            assert_eq!(shown.remaining, sample.remaining);
        }
    }
}

#[test]
fn a_grab_uses_the_displayed_pixel_without_disturbing_another_throw() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut scene = coast(desktop());
    let a = scene.add(&sprite, (30, 60), None, None);
    let b = scene.add(&sprite, (30, 130), None, None);
    flick(&mut scene, a, (40, 0));
    flick(&mut scene, b, (40, 0));
    scene.advance(ms(52));
    let (_, shown, _) = scene.display_frames(true).next().unwrap();
    assert_eq!(shown, (74, 60));
    let (body, layout) = scene.input(a).unwrap();
    body.press_displayed((79, 65), shown, ms(52));
    assert_eq!(body.position(), shown);
    body.drag((115, 65), layout, ms(54));
    scene.advance(ms(54));
    let positions: Vec<_> = scene.display_frames(true).map(|(_, pos, _)| pos).collect();
    assert_eq!(positions, [(110, 60), (76, 130)]);
    scene.remove(a);
    scene.perform(b, Action::Physics);
    assert!(!scene.in_motion());
}

#[test]
fn zero_gravity_allows_sleep_throws_and_a_return_to_free_fall() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut scene = Scene::new(desktop());
    scene.set_gravity(Gravity::Off);
    let pip = scene.add(&sprite, (30, 60), None, None);
    let other = scene.add(&sprite, (20, 140), None, None);
    flick(&mut scene, pip, (40, 0));
    scene.advance(ms(120));
    assert_eq!(scene.get(pip).unwrap().position(), (150, 60));
    assert_eq!(scene.get(other).unwrap().position(), (20, 140));
    let (_, _, sample) = scene.frames().find(|(id, _, _)| *id == other).unwrap();
    assert!(sample.remaining.is_none_or(|r| r > ms(8)));
    scene.set_gravity(Gravity::On);
    scene.advance(ms(200));
    let (x, y) = scene.get(pip).unwrap().position();
    assert_eq!(x, 230);
    assert!(y > 60);
    assert!(scene.get(other).unwrap().position().1 > 140);
}

#[test]
fn mouse_gravity_pulls_from_the_center_and_tracks_changes_across_layout_updates() {
    let pack = Sprite::load("examples/pip.spr").unwrap();
    let trace = |interval| {
        let mut scene = Scene::new(Desktop::new([[-600, -400, 0, 0]]).unwrap());
        let id = scene.add(&pack, (-319, -33), None, Some(6));
        scene.set_gravity(Gravity::Mouse);
        scene.set_cursor(Some((-300, -180)));
        for t in (0..200).step_by(interval) {
            scene.advance(ms(t));
        }
        scene.advance(ms(200));
        let (x, y) = scene.get(id).unwrap().position();
        assert_eq!(x, -319);
        assert!(y < -45);
        scene.set_cursor(Some((-110, -120)));
        scene.relayout(Desktop::new([[-600, -400, 0, 0]]).unwrap());
        for t in (200..500).step_by(interval) {
            scene.advance(ms(t));
        }
        scene.advance(ms(500));
        let after = scene.get(id).unwrap().position();
        assert!(after.0 > x + 20 && after.1 < y);
        assert!(scene.get(id).unwrap().roaming());
        after
    };
    assert_eq!(trace(7), trace(33));
}

#[test]
fn held_fixed_preview_and_noncolliding_sprites_ignore_the_cursor() {
    let pack = Sprite::load("examples/pip.spr").unwrap();
    let ghost = Sprite::from_bytes(
        br#"{"SPRITE_META_DATA":{"flags":["disableSpriteCollide"]},"SPRITE_STATE_DEFAULT":{"uri":"pip.png","cropW":"40","cropH":"35"}}"#,
        |_| Ok(include_bytes!("../examples/pip.png").to_vec()),
    )
    .unwrap();
    let mut scene = Scene::new(desktop());
    let pinned = scene.add(&pack, (10, 40), None, None);
    scene.perform(pinned, Action::Physics);
    let grabbed = scene.add(&pack, (70, 40), None, None);
    scene.input(grabbed).unwrap().0.press((80, 50), ms(0));
    scene.add(&pack, (130, 40), Some(State::Walk(Facing::Left)), None);
    scene.add(&ghost, (190, 40), None, None);
    scene.set_gravity(Gravity::Mouse);
    scene.set_cursor(Some((260, 180)));
    scene.advance(ms(240));
    let positions: Vec<_> = scene.frames().map(|(_, pos, _)| pos).collect();
    assert_eq!(positions, [(10, 40), (70, 40), (130, 40), (190, 40)]);
    scene.perform(pinned, Action::Physics);
    scene.advance(ms(480));
    let (x, y) = scene.get(pinned).unwrap().position();
    assert!(x > 10 && y > 40);
}

#[test]
fn a_wrap_keeps_both_velocity_components_and_waits_for_the_entire_canvas() {
    let pip = Sprite::load("examples/pip.spr").unwrap();
    let (w, h) = pip.dimensions();
    assert_eq!((w, h), (38, 33));
    for (start, delta, expected) in [
        ((160, 80), (40, 0), (22, 80)),
        ((100, 80), (-40, 0), (238, 80)),
        ((70, 40), (0, 40), (70, 7)),
        ((70, 100), (0, -40), (70, 133)),
        ((160, 60), (40, 40), (22, 27)),
    ] {
        let trace = |interval| {
            let mut scene = coast(desktop());
            let id = scene.add(&pip, start, None, None);
            flick(&mut scene, id, delta);
            for t in (40..=200).step_by(interval) {
                scene.advance(ms(t));
            }
            scene.advance(ms(200));
            let mut positions = vec![scene.get(id).unwrap().position()];
            for t in (240..2400).step_by(interval) {
                scene.advance(ms(t));
                if t % 120 == 0 {
                    positions.push(scene.get(id).unwrap().position());
                }
            }
            positions
        };
        let positions = trace(8);
        assert_eq!(positions[0], expected);
        assert_eq!(positions, trace(24));
    }
    let mut scene = coast(desktop());
    let id = scene.add(&pip, (160, 80), None, None);
    flick(&mut scene, id, (40, 0));
    scene.advance(ms(136));
    assert_eq!(scene.get(id).unwrap().position(), (296, 80));
    scene.advance(ms(144));
    assert_eq!(scene.get(id).unwrap().position(), (-34, 80));
    scene.advance(ms(148));
    assert_eq!(scene.display_frames(true).next().unwrap().1, (-38, 80));
    scene.set_screen_edges(ScreenEdges::Bounce);
    assert_eq!(scene.get(id).unwrap().position(), (0, 80));
    assert_eq!(scene.display_frames(true).next().unwrap().1, (0, 80));
}

#[test]
fn a_walker_crosses_shared_seams_and_wraps_only_within_the_connected_span() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let layout = || Desktop::new([[-300, -200, 0, 200], [0, 0, 300, 200], [380, 0, 700, 200]]).unwrap();
    for (height, expected) in [(-100, -278), (70, 60)] {
        let mut scene = coast(layout());
        let fox = scene.add(&sprite, (-140, height), None, None);
        flick(&mut scene, fox, (40, 0));
        scene.advance(ms(120));
        scene.relayout(layout());
        scene.advance(ms(200));
        assert_eq!(scene.get(fox).unwrap().position(), (expected, height));
        scene.relayout(Desktop::new([[0, 0, 300, 200]]).unwrap());
        assert_eq!(scene.get(fox).unwrap().position(), (expected.max(0), height.max(0)));
    }
    let mut scene = Scene::new(layout());
    scene.set_screen_edges(ScreenEdges::WrapSides);
    let fox = scene.add(&sprite, (245, 167), None, None);
    scene.control(Some((fox, Controls { right: true, ..Default::default() })));
    for t in (0..=800).step_by(16) {
        scene.advance(ms(t));
        scene.relayout(layout());
    }
    let actor = scene.get(fox).unwrap();
    assert_eq!(actor.pose(), State::Walk(Facing::Right));
    assert_eq!(actor.position().1, 167);
    assert!((-270..-205).contains(&actor.position().0));
    assert!(scene.available(fox, Action::Jump));
    scene.set_screen_edges(ScreenEdges::Wrap);
    assert!(!scene.available(fox, Action::Jump));
    scene.advance(ms(1000));
    assert!(scene.get(fox).unwrap().position().1 < 0);
}

#[test]
fn window_edges_do_not_block_reentry_but_an_interior_wall_still_bounces_a_throw() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    // Pip is 38 pixels wide. An exact fit is enough space to bounce.
    for (left, expected) in [(0, 22), (16, 22), (37, 22), (38, -7), (50, 8)] {
        let mut scene = coast(desktop().with_windows(vec![Window { id: 7, solid: true, bounds: [left, 25, 110, 150] }]));
        let id = scene.add(&sprite, (160, 80), None, None);
        flick(&mut scene, id, (40, 0));
        scene.advance(ms(200));
        assert_eq!(scene.get(id).unwrap().position(), (expected, 80));
    }
}

#[test]
fn a_ledge_near_the_ceiling_only_bounces_the_arrival_that_fits() {
    let pip = Sprite::load("examples/pip.spr").unwrap();
    let wisp = Sprite::load("examples/wisp.spr").unwrap();
    let top = wisp.dimensions().1 as i32;
    assert!(top < pip.dimensions().1 as i32);
    for (sprite, fits) in [(&pip, false), (&wisp, true)] {
        let ledge = Window { id: 1, solid: true, bounds: [16, top, 284, 184] };
        let mut scene = coast(desktop().with_windows(vec![ledge]));
        let id = scene.add(sprite, (70, 60), None, None);
        flick(&mut scene, id, (0, 40));
        scene.advance(ms(200));
        assert_eq!(scene.get(id).unwrap().position().1 < 0, fits);
    }
}

#[test]
fn a_wall_near_a_shared_monitor_seam_still_bounces_a_throw() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let screen = Desktop::new([[-300, 0, 0, 200], [0, 0, 300, 200]]).unwrap();
    let mut scene = coast(screen.with_windows(vec![Window { id: 1, solid: true, bounds: [16, 16, 284, 184] }]));
    let id = scene.add(&sprite, (-120, 80), None, None);
    flick(&mut scene, id, (40, 0));
    scene.advance(ms(104));
    assert_eq!(scene.get(id).unwrap().position(), (-22, 80));
    scene.advance(ms(160));
    assert!(scene.get(id).unwrap().position().0 < -22);
}

fn walk_to_edge(right: bool) -> (Scene, Id) {
    let pack = Sprite::load("examples/pip.spr").unwrap();
    let mut scene = Scene::new(desktop());
    scene.set_screen_edges(ScreenEdges::WrapSides);
    let fox = scene.add(&pack, (if right { 246 } else { 16 }, 167), None, None);
    scene.control(Some((fox, Controls { left: !right, right, ..Default::default() })));
    scene.advance(ms(184));
    scene.control(None);
    (scene, fox)
}

#[test]
fn a_walker_stops_partway_across_either_edge_and_can_be_grabbed_there() {
    for right in [false, true] {
        let (mut scene, id) = walk_to_edge(right);
        let mut x = scene.get(id).unwrap().position().0;
        for t in (192..=904).step_by(8) {
            scene.advance(ms(t));
            let next = scene.get(id).unwrap().position().0;
            assert!(if right { next >= x } else { next <= x }, "reversed at {x}");
            x = next;
        }
        assert!(if right { (263..300).contains(&x) } else { (-37..0).contains(&x) });
        assert!(!scene.in_motion());
        scene.relayout(desktop());
        scene.advance(ms(5000));
        let (_, at, frame) = scene.frames().next().unwrap();
        assert_eq!(at, (x, 167));
        let pixel = frame
            .image
            .enumerate_pixels()
            .find_map(|(i, j, pixel)| {
                let px = x + i as i32;
                (pixel[3] != 0 && (0..300).contains(&px)).then_some((px, at.1 + j as i32))
            })
            .expect("part of Pip is still visible");
        let (body, desktop) = scene.input(id).unwrap();
        body.press_displayed(pixel, at, ms(5000));
        let dx = if right { -4 } else { 4 };
        body.drag((pixel.0 + dx, pixel.1), desktop, ms(5016));
        assert_eq!(body.position(), (x + dx, at.1));
    }
}

#[test]
fn pinning_closing_an_edge_or_removing_a_monitor_keeps_the_whole_sprite_reachable() {
    let (mut scene, id) = walk_to_edge(true);
    assert!(scene.get(id).unwrap().position().0 > 262);
    scene.perform(id, Action::Physics);
    assert_eq!(scene.get(id).unwrap().position(), (262, 167));
    assert!(!scene.get(id).unwrap().physics());

    let (mut scene, id) = walk_to_edge(false);
    scene.set_screen_edges(ScreenEdges::Bounce);
    assert_eq!(scene.get(id).unwrap().position(), (0, 167));

    let (mut scene, id) = walk_to_edge(true);
    scene.relayout(Desktop::new([[-300, 0, 0, 200]]).unwrap());
    assert_eq!(scene.get(id).unwrap().position(), (-38, 167));
}

#[test]
fn a_motionless_drop_stays_where_released_at_an_open_edge() {
    let pack = Sprite::load("examples/pip.spr").unwrap();
    for origin in [(-12, 60), (280, 60), (100, -14), (100, 188)] {
        let mut scene = coast(desktop());
        let id = scene.place(&pack, origin, None);
        scene.advance(ms(1200));
        assert_eq!(scene.get(id).unwrap().position(), origin);
        assert!(!scene.in_motion());
    }
}

#[test]
fn switching_to_full_wrap_releases_a_sleeping_walker_even_with_a_taskbar_at_the_floor() {
    let pack = Sprite::load("examples/pip.spr").unwrap();
    let area = Desktop::from_displays([([0, 0, 300, 240], 200)]).unwrap();
    let mut scene = Scene::new(area);
    let fox = scene.add(&pack, (90, 167), None, None);
    scene.advance(ms(40));
    assert!(scene.available(fox, Action::DropThrough));
    scene.set_screen_edges(ScreenEdges::Wrap);
    assert!(!scene.available(fox, Action::Jump));
    scene.advance(ms(240));
    assert!((200..240).contains(&scene.get(fox).unwrap().position().1));
    scene.advance(ms(320));
    assert!(scene.get(fox).unwrap().position().1 < 0);
}

#[test]
fn pointer_sampling_is_limited_to_grabs_and_live_mouse_gravity() {
    let pack = Sprite::load("examples/pip.spr").unwrap();
    let mut scene = Scene::new(desktop());
    let fox = scene.add(&pack, (130, 100), None, None);
    assert!(!scene.needs_cursor());
    scene.set_gravity(Gravity::Mouse);
    assert!(scene.needs_cursor());
    scene.set_cursor(None);
    scene.advance(ms(120));
    assert_eq!(scene.get(fox).unwrap().position(), (130, 100));
    scene.perform(fox, Action::Physics);
    assert!(!scene.needs_cursor());
    scene.set_gravity(Gravity::Off);
    scene.input(fox).unwrap().0.press((144, 113), ms(120));
    assert!(scene.needs_cursor());
    let (body, desktop) = scene.input(fox).unwrap();
    body.cancel(desktop, ms(140));
    assert!(!scene.needs_cursor());
}
