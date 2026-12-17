use std::time::Duration;

use sprites::{Action, Controls, Desktop, Facing, Scene, Sprite, State, Window};

fn desktop(windows: Vec<Window>) -> Desktop {
    Desktop::new([[0, 0, 1280, 600]]).unwrap().with_windows(windows)
}

fn advance(scene: &mut Scene, from: u64, to: u64, interval: usize) {
    for time in (from..to).step_by(interval) {
        scene.advance(Duration::from_millis(time));
    }
    scene.advance(Duration::from_millis(to));
}

#[test]
fn authored_pace_changes_keyboard_and_roaming_speed_without_resizing_the_sprite() {
    let distance = |rate: &str, keyboard| {
        let definition = serde_json::json!({
            "SPRITE_META_DATA": {"actions":["walk"],"flags":["disableJump"]},
            "SPRITE_STATE_DEFAULT": {"uri":"pip.png","cropW":"40","cropH":"35"},
            "SPRITE_STATE_WALK_LEFT": {"walkMultiplier":rate},
            "SPRITE_STATE_WALK_RIGHT": {"walkMultiplier":rate}
        });
        let sprite = Sprite::from_bytes(definition.to_string().as_bytes(), |_| Ok(include_bytes!("../examples/pip.png").to_vec())).unwrap();
        let mut scene = Scene::new(desktop(vec![]));
        let id = scene.add(&sprite, (600, 600), None, Some(7));
        if keyboard {
            scene.control(Some((id, Controls { right: true, ..Default::default() })));
        }
        let start = if keyboard { 400 } else { 2900 };
        advance(&mut scene, 0, start, 8);
        let (x, y) = scene.get(id).unwrap().position();
        advance(&mut scene, start, start + 200, 8);
        let (end, floor) = scene.get(id).unwrap().position();
        assert_eq!(y, floor);
        assert_eq!(floor, 600 - sprite.dimensions().1 as i32);
        (end - x).abs()
    };
    for keyboard in [true, false] {
        let normal = distance("1", keyboard);
        assert!(normal > 8);
        assert!((2 * distance("0.5", keyboard) - normal).abs() <= 2);
        assert!((distance("2", keyboard) - 2 * normal).abs() <= 2);
    }
}

#[test]
fn auto_move_keeps_each_preference_and_leaves_the_ledge_and_keyboard_live() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut scene = Scene::new(desktop(vec![Window { id: 1, bounds: [50, 250, 340, 320], solid: true }]));
    let pip = scene.add(&sprite, (100, 217), None, Some(7));
    let still = scene.add(&sprite, (950, 567), None, None);
    scene.set_auto_move(false);
    let guest = scene.add(&sprite, (530, 100), None, Some(8));
    scene.perform(guest, Action::Duplicate(1));
    let copy = scene.frames().last().unwrap().0;
    scene.perform(guest, Action::Roam);
    advance(&mut scene, 0, 5000, 16);
    assert_eq!(scene.get(pip).unwrap().position(), (100, 217));
    assert_eq!(scene.get(guest).unwrap().position(), (530, 567));
    assert_eq!(scene.get(copy).unwrap().position(), (578, 567));
    scene.relayout(desktop(vec![]));
    advance(&mut scene, 5000, 6500, 16);
    assert_eq!(scene.get(pip).unwrap().position(), (100, 567));
    scene.control(Some((pip, Controls { right: true, jump: true, ..Default::default() })));
    advance(&mut scene, 6500, 6700, 16);
    let (x, y) = scene.get(pip).unwrap().position();
    assert!(x > 120 && y < 500);
    scene.control(None);
    advance(&mut scene, 6700, 8400, 16);
    let settled = scene.get(pip).unwrap().position();
    advance(&mut scene, 8400, 12000, 16);
    assert_eq!(scene.get(pip).unwrap().position(), settled);
    scene.set_auto_move(true);
    advance(&mut scene, 12000, 13000, 16);
    assert_eq!(scene.get(pip).unwrap().position(), settled);
    advance(&mut scene, 13000, 14900, 16);
    assert_ne!(scene.get(pip).unwrap().position(), settled);
    assert!(scene.get(copy).unwrap().roaming());
    assert!(!scene.get(guest).unwrap().roaming());
    assert!(!scene.get(still).unwrap().roaming());
    assert_eq!(scene.get(still).unwrap().position(), (950, 567));
}

#[test]
fn turning_off_auto_move_wakes_hovering_flyers_but_the_player_can_still_fly() {
    let sprite = Sprite::load("examples/wisp.spr").unwrap();
    let floor = 600 - sprite.dimensions().1 as i32;
    let mut scene = Scene::new(desktop(vec![]));
    let wisp = scene.add(&sprite, (410, 120), None, Some(9));
    advance(&mut scene, 0, 500, 16);
    assert_eq!(scene.get(wisp).unwrap().position().1, 120);
    scene.set_auto_move(false);
    advance(&mut scene, 500, 3000, 16);
    assert_eq!(scene.get(wisp).unwrap().position(), (410, floor));
    scene.control(Some((wisp, Controls { up: true, ..Default::default() })));
    advance(&mut scene, 3000, 3450, 16);
    assert!(scene.get(wisp).unwrap().position().1 < floor - 50);
    scene.control(None);
    advance(&mut scene, 3450, 5000, 16);
    assert_eq!(scene.get(wisp).unwrap().position(), (410, floor));
    scene.set_auto_move(true);
    advance(&mut scene, 5000, 8000, 16);
    assert!(matches!(scene.get(wisp).unwrap().pose(), State::Fly(_)));
    assert_ne!(scene.get(wisp).unwrap().position().0, 410);
}

#[test]
fn focus_suspends_only_the_controlled_walker_and_blur_restores_its_preference() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut scene = Scene::new(desktop(vec![]));
    let pip = scene.add(&sprite, (100, 567), None, Some(7));
    let other = scene.add(&sprite, (700, 567), None, Some(7));
    scene.control(Some((pip, Controls::default())));
    let (body, desktop) = scene.input(pip).unwrap();
    body.press((120, 580), Duration::ZERO);
    body.release((120, 580), desktop, Duration::from_millis(40));
    assert_eq!(body.pose(), State::Stand(Facing::Right));
    advance(&mut scene, 40, 2800, 16);
    assert_eq!(scene.get(pip).unwrap().position(), (100, 567));
    assert!(scene.get(other).unwrap().position().0 > 730);
    scene.control(Some((pip, Controls { right: true, ..Default::default() })));
    advance(&mut scene, 2800, 3400, 16);
    assert!(scene.get(pip).unwrap().position().0 > 185);
    assert_eq!(scene.get(pip).unwrap().pose(), State::Walk(Facing::Right));
    scene.control(None);
    advance(&mut scene, 3400, 4000, 16);
    let stopped = scene.get(pip).unwrap().position();
    assert!(stopped.0 < 250);
    assert_eq!(scene.get(pip).unwrap().pose(), State::Stand(Facing::Right));
    advance(&mut scene, 4000, 6900, 16);
    assert_ne!(scene.get(pip).unwrap().position(), stopped);
    assert!(scene.get(pip).unwrap().roaming());
}

#[test]
fn one_press_jumps_once_and_controlled_paths_are_repeatable() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let trace = |interval| {
        let mut scene = Scene::new(desktop(vec![]));
        let pip = scene.add(&sprite, (510, 567), None, None);
        let keys = Controls { left: true, jump: true, ..Default::default() };
        scene.control(Some((pip, keys)));
        advance(&mut scene, 0, 240, interval);
        let in_air = scene.get(pip).unwrap();
        assert_eq!(in_air.pose(), State::Jump(Facing::Left));
        let apex = in_air.position();
        assert!(apex.1 < 485 && apex.0 < 480);
        advance(&mut scene, 240, 1300, interval);
        scene.control(Some((pip, keys)));
        advance(&mut scene, 1300, 1500, interval);
        let landed = scene.get(pip).unwrap().position();
        assert_eq!(landed.1, 567);
        scene.control(Some((pip, Controls::default())));
        scene.control(Some((pip, keys)));
        advance(&mut scene, 1500, 1710, interval);
        assert!(scene.get(pip).unwrap().position().1 < 485);
        scene.control(None);
        advance(&mut scene, 1710, 4300, interval);
        assert!(!scene.get(pip).unwrap().roaming());
        (apex, landed, scene.get(pip).unwrap().position())
    };
    assert_eq!(trace(7), trace(33));
}

#[test]
fn down_drops_through_one_ledge_while_movement_allows_passing_a_side() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut scene = Scene::new(desktop(vec![
        Window { id: 1, bounds: [50, 250, 340, 320], solid: true },
        Window { id: 2, bounds: [50, 440, 600, 520], solid: true },
        Window { id: 3, bounds: [250, 330, 450, 415], solid: true },
    ]));
    let pip = scene.add(&sprite, (140, 217), None, None);
    scene.control(Some((pip, Controls { down: true, ..Default::default() })));
    advance(&mut scene, 0, 1100, 16);
    assert_eq!(scene.get(pip).unwrap().position(), (140, 407));
    scene.control(Some((pip, Controls { right: true, ..Default::default() })));
    advance(&mut scene, 1100, 2110, 16);
    assert!(scene.get(pip).unwrap().position().0 > 300);
    scene.control(Some((pip, Controls { left: true, right: true, ..Default::default() })));
    advance(&mut scene, 2110, 2600, 16);
    assert_eq!(scene.get(pip).unwrap().pose(), State::Stand(Facing::Right));
}

#[test]
fn directional_control_works_in_flight_and_ignores_pinned_sprites() {
    let sprite = Sprite::load("examples/wisp.spr").unwrap();
    let mut scene = Scene::new(desktop(vec![]));
    let wisp = scene.add(&sprite, (560, 300), None, Some(17));
    let up = Controls { up: true, right: true, ..Default::default() };
    scene.control(Some((wisp, up)));
    advance(&mut scene, 0, 500, 20);
    let (x, y) = scene.get(wisp).unwrap().position();
    assert!(x > 630 && y < 230);
    scene.control(Some((wisp, Controls { down: true, ..Default::default() })));
    advance(&mut scene, 500, 1100, 20);
    assert!(scene.get(wisp).unwrap().position().1 > y + 55);
    scene.perform(wisp, Action::Physics);
    let pinned = scene.get(wisp).unwrap().position();
    scene.control(Some((wisp, up)));
    advance(&mut scene, 1100, 3500, 16);
    assert_eq!(scene.get(wisp).unwrap().position(), pinned);
}

#[test]
fn held_lift_respects_the_packs_jump_flag() {
    for disabled in [false, true] {
        let definition = serde_json::json!({
            "SPRITE_META_DATA":{"flags": if disabled {vec!["disableJump"]} else {vec![]}},
            "SPRITE_STATE_DEFAULT":{"uri":"pip.png","cropW":"40","cropH":"35"}
        });
        let sprite = Sprite::from_bytes(definition.to_string().as_bytes(), |_| Ok(include_bytes!("../examples/pip.png").to_vec())).unwrap();
        let mut scene = Scene::new(desktop(vec![]));
        let floor = 600 - sprite.dimensions().1 as i32;
        let id = scene.add(&sprite, (30, floor), None, None);
        scene.control(Some((id, Controls { up: true, ..Default::default() })));
        advance(&mut scene, 0, 500, 16);
        assert_eq!(scene.get(id).unwrap().position().1 == floor, disabled);
        scene.control(None);
        advance(&mut scene, 500, 1800, 16);
        assert_eq!(scene.get(id).unwrap().position().1, floor);
    }
}
