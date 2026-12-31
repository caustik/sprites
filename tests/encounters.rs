use std::time::Duration;

use sprites::{Action, Controls, Desktop, Facing, Gravity, Id, Original, Scene, ScreenEdges, Sprite, State, Window};

fn room() -> Desktop {
    Desktop::new([[0, 0, 640, 360]]).unwrap()
}

fn advance(scene: &mut Scene, start: u64, end: u64) {
    for t in (start..end).step_by(16).chain([end]) {
        scene.advance(Duration::from_millis(t));
    }
}

fn invite(scene: &mut Scene, who: Original, x: i32, floor: i32, seed: u64) -> Id {
    let sprite = who.load().unwrap();
    scene.add(&sprite, (x, floor - sprite.dimensions().1 as i32), None, Some(seed))
}

#[test]
fn quiet_neighbours_face_one_another_and_doze_until_interrupted() {
    let mut scene = Scene::new(room());
    let moss = invite(&mut scene, Original::Moss, 100, 360, 3);
    let soot = invite(&mut scene, Original::Soot, 166, 360, 2);
    advance(&mut scene, 0, 3000);
    assert_eq!(scene.get(moss).unwrap().pose(), State::Stand(Facing::Right));
    assert_eq!(scene.get(soot).unwrap().pose(), State::Stand(Facing::Left));
    assert!(!scene.in_motion());
    advance(&mut scene, 3000, 4700);
    assert_eq!(scene.get(soot).unwrap().position().0, 166);
    scene.control(Some((soot, Controls { right: true, ..Default::default() })));
    advance(&mut scene, 4700, 4900);
    assert!(scene.get(soot).unwrap().position().0 > 180);
    assert_eq!(scene.get(moss).unwrap().position().0, 100);
}

#[test]
fn a_curious_walker_runs_after_a_low_flyer_without_steering_it() {
    let trace = |company: bool, interval| {
        let mut scene = Scene::new(room());
        let bee = invite(&mut scene, Original::Bumble, 260, 274, 8);
        let pip = company.then(|| invite(&mut scene, Original::Pip, 120, 360, 3));
        let mut frames = vec![];
        for t in (0..=3600).step_by(interval) {
            scene.advance(Duration::from_millis(t));
            if t % 120 == 0 {
                frames.push((scene.get(bee).unwrap().position(), pip.map(|id| scene.get(id).unwrap().position())));
            }
        }
        frames
    };
    let pair = trace(true, 8);
    assert_eq!(pair, trace(true, 30));
    assert!(pair[19].1.unwrap().0 > 200);
    for (together, alone) in pair.iter().zip(trace(false, 8)) {
        assert_eq!(together.0, alone.0);
    }
}

fn ledge() -> (Scene, Id) {
    let mut scene = Scene::new(room().with_windows(vec![Window { id: 1, bounds: [30, 180, 200, 240], solid: true }]));
    let pip = invite(&mut scene, Original::Pip, 136, 180, 7);
    advance(&mut scene, 0, 2400);
    let actor = scene.get(pip).unwrap();
    assert_eq!(actor.pose(), State::Stand(Facing::Right));
    assert!((168..=188).contains(&actor.position().0));
    (scene, pip)
}

#[test]
fn a_ledge_pause_needs_a_real_takeoff_surface() {
    let (mut scene, pip) = ledge();
    let at = scene.get(pip).unwrap().position();
    advance(&mut scene, 2400, 2580);
    assert_eq!(scene.get(pip).unwrap().position(), at);
    advance(&mut scene, 2580, 2980);
    let (x, y) = scene.get(pip).unwrap().position();
    assert!(x > 200 && y < at.1 - 20, "expected a leap, got {x} {y}");

    let (mut scene, pip) = ledge();
    scene.relayout(room());
    advance(&mut scene, 2400, 2980);
    assert!(scene.get(pip).unwrap().position().1 > at.1 + 140);
    assert_eq!(scene.get(pip).unwrap().position().0, at.0);
}

fn stack() -> (Scene, Id, Id) {
    let mut scene = Scene::new(room());
    let frog = invite(&mut scene, Original::Pogo, 240, 360, 2);
    let rider = invite(&mut scene, Original::Pip, 244, 285, 3);
    advance(&mut scene, 0, 360);
    (scene, frog, rider)
}

#[test]
fn pogo_reacts_to_a_landing_through_the_existing_stack_physics() {
    let (mut scene, frog, rider) = stack();
    let height = |s: &Scene, id| s.get(id).unwrap().position().1;
    let base = height(&scene, frog);
    let top = height(&scene, rider);
    advance(&mut scene, 360, 860);
    let rise = base - height(&scene, frog);
    assert!(rise > 70, "base rose by {rise}");
    assert!(top - height(&scene, rider) > rise + 20);
}

#[test]
fn a_pending_hop_yields_to_input_and_changes_of_plan() {
    for action in 0..8 {
        let (mut scene, frog, rider) = stack();
        let before = scene.get(frog).unwrap().position();
        match action {
            0 => scene.remove(rider),
            1 => scene.control(Some((frog, Controls::default()))),
            2 => scene.set_auto_move(false),
            3 => scene.perform(frog, Action::Roam),
            4 => scene.perform(frog, Action::Physics),
            5 => scene.control(Some((rider, Controls { left: true, ..Default::default() }))),
            6 => {
                scene.set_gravity(Gravity::Off);
                scene.set_gravity(Gravity::On);
            }
            _ => scene.input(rider).unwrap().0.press((250, 300), Duration::from_millis(360)),
        }
        advance(&mut scene, 360, 860);
        assert_eq!(scene.get(frog).unwrap().position(), before, "case {action}");
    }
}

#[test]
fn a_visitor_is_noticed_by_only_the_nearest_idle_walker() {
    let mut send = Scene::new(room());
    send.set_screen_edges(ScreenEdges::WrapSides);
    let id = invite(&mut send, Original::Tumble, 578, 355, 4);
    let (body, desktop) = send.input(id).unwrap();
    body.press((584, 320), Duration::ZERO);
    body.release((704, 320), desktop, Duration::from_millis(8));
    let mut arrival = None;
    assert_eq!(
        send.send_flights(Duration::from_millis(104), |flight| {
            arrival = Some(flight);
            true
        }),
        1
    );
    let arrival = arrival.unwrap();
    let art = Original::Tumble.load().unwrap();
    let mut scene = Scene::new(room());
    scene.set_screen_edges(ScreenEdges::WrapSides);
    let first = invite(&mut scene, Original::Moss, 55, 360, 5);
    let second = invite(&mut scene, Original::Moss, 120, 360, 6);
    assert!(scene.arrive(arrival.clone(), &art).is_some());
    assert_eq!(scene.get(first).unwrap().pose(), State::Stand(Facing::Left));
    assert_eq!(scene.get(second).unwrap().pose(), State::Stand(Facing::Right));
    let mut quiet = Scene::new(room());
    quiet.set_screen_edges(ScreenEdges::WrapSides);
    quiet.set_auto_move(false);
    let still = invite(&mut quiet, Original::Moss, 55, 360, 5);
    assert!(quiet.arrive(arrival, &art).is_some());
    assert_eq!(quiet.get(still).unwrap().pose(), State::Stand(Facing::Right));
}

// This is the same single-frame definition with and without the optional field.
fn walker(personality: Option<&str>, flags: &[&str]) -> Sprite {
    let mut pack = serde_json::json!({
        "SPRITE_META_DATA": {"actions":["walk"], "flags":flags},
        "SPRITE_STATE_DEFAULT": {"uri":"pip.png","cropW":"40","cropH":"35"},
    });
    if let Some(name) = personality {
        pack["SPRITE_META_DATA"]["personality"] = name.into();
    }
    Sprite::from_bytes(pack.to_string().as_bytes(), |_| Ok(include_bytes!("../examples/pip.png").to_vec())).unwrap()
}

#[test]
fn legacy_walkers_greet_and_unknown_personalities_fall_back() {
    for mood in [None, Some("from the future")] {
        let walker = walker(mood, &[]);
        let mut scene = Scene::new(room());
        let a = scene.add(&walker, (120, 360), None, Some(3));
        let b = scene.add(&walker, (182, 360), None, Some(8));
        advance(&mut scene, 0, 2000);
        assert_eq!(scene.get(a).unwrap().pose(), State::Stand(Facing::Right));
        assert_eq!(scene.get(b).unwrap().pose(), State::Stand(Facing::Left));
        assert!(!scene.in_motion());
        advance(&mut scene, 2000, 3600);
        assert_ne!(scene.get(a).unwrap().position().0, 120);
    }
}

#[test]
fn a_bouncy_pack_cannot_override_disable_jump() {
    let walker = walker(Some("bouncy"), &["disableJump"]);
    let mut scene = Scene::new(room());
    let base = scene.add(&walker, (240, 360), None, Some(2));
    invite(&mut scene, Original::Pip, 240, 285, 3);
    let floor = scene.get(base).unwrap().position().1;
    for t in (0..1600).step_by(16) {
        scene.advance(Duration::from_millis(t));
        assert_eq!(scene.get(base).unwrap().position().1, floor);
    }
}

#[test]
fn a_focused_passenger_can_steer_during_the_hop() {
    let mut scene = Scene::new(room());
    let base = invite(&mut scene, Original::Pogo, 240, 360, 2);
    let rider = invite(&mut scene, Original::Pip, 244, 285, 3);
    scene.control(Some((rider, Controls::default())));
    let start = scene.get(base).unwrap().position().1;
    advance(&mut scene, 0, 860);
    assert!(start - scene.get(base).unwrap().position().1 > 70);
    scene.control(Some((rider, Controls { right: true, ..Default::default() })));
    advance(&mut scene, 860, 1100);
    assert!(scene.get(rider).unwrap().position().0 > 270);
}
