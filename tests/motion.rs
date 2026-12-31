use std::time::Duration;

use sprites::Facing::{Left, Right};
use sprites::{Character, Desktop, PointerPress, Sprite, State};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn pip() -> Sprite {
    Sprite::load("examples/pip.spr").unwrap()
}

fn advance(character: &mut Character, desktop: &Desktop, start: u64, end: u64) {
    for tick in (start..end).step_by(16) {
        character.sample(desktop, ms(tick)).unwrap();
    }
    character.sample(desktop, ms(end)).unwrap();
}

#[test]
fn throws_follow_the_same_path_at_different_refresh_rates() {
    let desktop = Desktop::new([[-1000, -500, 3000, 700]]).unwrap();
    let sprite = pip();
    let trajectory = |hz: u64| {
        let mut actor = Character::new(&sprite, &desktop, (-500, 300), None);
        actor.press((-482, 312), ms(0));
        actor.drag((-457, 287), &desktop, ms(25));
        actor.release((-432, 262), &desktop, ms(50));
        let mut samples = Vec::new();
        for frame in 1..=hz * 3 {
            let now = ms(50) + Duration::from_secs_f64(frame as f64 / hz as f64);
            let sample = actor.sample(&desktop, now).unwrap();
            if frame % (hz / 2) == 0 {
                samples.push((actor.position(), actor.pose(), sample.image));
            }
        }
        samples
    };
    let reference = trajectory(30);
    let ((_, y), pose, _) = reference[0];
    assert!(y < 250);
    assert_eq!(pose, State::Jump(Right));
    assert_eq!(reference.last().unwrap().1, State::Stand(Right));
    for hz in [60, 120, 144, 240] {
        assert!(trajectory(hz) == reference, "trajectory or animation diverged at {hz} Hz");
    }
}

#[test]
fn a_drop_bounces_then_sleeps_on_the_floor_without_jitter() {
    let desktop = Desktop::new([[0, 0, 640, 600]]).unwrap();
    let sprite = pip();
    let floor = 600 - sprite.dimensions().1 as i32;
    let mut actor = Character::new(&sprite, &desktop, (100, 20), None);
    let first = actor.sample(&desktop, ms(0)).unwrap();
    assert_eq!(first.image, sprite.play(State::Jump(Right)).sample(ms(0)).unwrap().image);
    let mut landed = false;
    let mut rebounded = false;
    for t in (0..=2000).step_by(8) {
        actor.sample(&desktop, ms(t)).unwrap();
        let (_, y) = actor.position();
        assert!(y <= floor);
        rebounded |= landed && y < floor - 3;
        landed |= y == floor;
    }
    assert!(rebounded);
    assert_eq!(actor.pose(), State::Stand(Right));
    assert_eq!(actor.position(), (100, floor));
    let still = actor.sample(&desktop, ms(2010)).unwrap();
    assert!(still.remaining.unwrap() > ms(10));
    actor.sample(&desktop, ms(50_000)).unwrap();
    assert_eq!(actor.position(), (100, floor));
}

#[test]
fn drag_keeps_the_grab_pixel_and_a_flick_carries_through_landing() {
    let sprite = pip();
    let desktop = Desktop::new([[0, 0, 2400, 550]]).unwrap();
    let mut actor = Character::new(&sprite, &desktop, (1700, 375), None);
    actor.press((1718, 390), ms(0));
    actor.drag((1698, 390), &desktop, ms(20));
    assert!(actor.held());
    assert_eq!(actor.position(), (1680, 375));
    actor.release((1658, 390), &desktop, ms(60));
    assert!(!actor.held());
    assert_eq!(actor.position(), (1640, 375));
    assert_eq!(actor.pose(), State::Jump(Left));
    let mut poses = Vec::new();
    for t in (60..=2200).step_by(10) {
        actor.sample(&desktop, ms(t)).unwrap();
        if poses.last() != Some(&actor.pose()) {
            poses.push(actor.pose());
        }
    }
    assert_eq!(poses, [State::Jump(Left), State::Run(Left), State::Walk(Left), State::Stand(Left)]);
    assert!(actor.position().0 < 1050);
}

#[test]
fn a_drag_starts_on_either_axis_and_stays_active_back_inside_the_click_area() {
    let sprite = pip();
    let desktop = Desktop::new([[-640, -480, 0, 0]]).unwrap();
    let origin = (-120, -200);
    let press = PointerPress { position: (-110, -190), threshold: (8, 3) };
    for (dx, dy) in [(8, 0), (-8, 0), (0, 3), (0, -3)] {
        let mut body = Character::new(&sprite, &desktop, origin, None);
        body.press(press, ms(0));
        body.drag((-103, -188), &desktop, ms(8));
        assert_eq!(body.position(), origin);
        body.drag((-110 + dx, -190 + dy), &desktop, ms(16));
        assert_eq!(body.position(), (origin.0 + dx, origin.1 + dy));
        body.release((-109, -191), &desktop, ms(24));
        assert_eq!(body.position(), (origin.0 + 1, origin.1 - 1));
    }
}

#[test]
fn pausing_or_losing_capture_drops_without_a_stale_throw() {
    let sprite = pip();
    let desktop = Desktop::new([[0, 0, 640, 480]]).unwrap();
    for cancelled in [false, true] {
        let mut actor = Character::new(&sprite, &desktop, (90, 160), Some(State::Walk(Left)));
        advance(&mut actor, &desktop, 0, 100);
        assert_eq!(actor.position(), (90, 160));
        actor.press((100, 170), ms(100));
        actor.drag((240, 140), &desktop, ms(140));
        if cancelled {
            actor.cancel(&desktop, ms(142));
        } else {
            actor.release((240, 140), &desktop, ms(320));
        }
        advance(&mut actor, &desktop, 320, 2000);
        assert_eq!(actor.position(), (230, 480 - sprite.dimensions().1 as i32));
        assert!(!actor.held());
    }
}

#[test]
fn motion_crosses_a_shared_edge_but_cannot_escape_into_a_gap() {
    let desktop = Desktop::new([[-500, -200, 0, 400], [0, 0, 500, 400]]).unwrap();
    let sprite = pip();
    for (height, crosses) in [(-180, false), (100, true)] {
        let mut actor = Character::new(&sprite, &desktop, (-180, height), None);
        actor.press((-170, height + 10), ms(0));
        actor.release((-100, height + 10), &desktop, ms(50));
        advance(&mut actor, &desktop, 50, 200);
        assert_eq!(actor.position().0 > 0, crosses);
    }
    let upper = Desktop::new([[0, -600, 500, 0], [0, 0, 500, 400]]).unwrap();
    let mut actor = Character::new(&sprite, &upper, (100, -520), None);
    advance(&mut actor, &upper, 0, 2000);
    assert_eq!(actor.position(), (100, 400 - sprite.dimensions().1 as i32));
}

#[test]
fn monitor_removal_and_fast_throws_keep_the_sprite_reachable() {
    let sprite = pip();
    let old = Desktop::new([[-900, 0, 0, 500], [0, 0, 800, 600]]).unwrap();
    let desktop = Desktop::new([[0, 0, 800, 600]]).unwrap();
    let mut actor = Character::new(&sprite, &old, (-640, 100), None);
    advance(&mut actor, &old, 0, 1500);
    actor.relayout(&old, &desktop, ms(1500));
    assert_eq!(actor.position().0, 0);
    actor.press((10, 480), ms(1500));
    actor.release((710, 60), &desktop, ms(1501));
    let mut rebounded = false;
    for t in (1501..3500).step_by(8) {
        actor.sample(&desktop, ms(t)).unwrap();
        let (x, y) = actor.position();
        rebounded |= actor.pose() == State::Jump(Left);
        assert!((0..=800 - sprite.dimensions().0 as i32).contains(&x));
        assert!((0..=600 - sprite.dimensions().1 as i32).contains(&y));
    }
    assert!(rebounded);
    assert!(matches!(actor.pose(), State::Stand(_)));
}

#[test]
fn clicks_preserve_pose_previews_and_fixed_packs_stay_put() {
    let desktop = Desktop::new([[0, 0, 640, 480]]).unwrap();
    let definition =
        br#"{"SPRITE_META_DATA":{"flags":["disablePhysics"]},"SPRITE_STATE_DEFAULT":{"uri":"pip.png","cropW":"40","cropH":"35"}}"#;
    let sprite = Sprite::from_bytes(definition, |_| Ok(include_bytes!("../examples/pip.png").to_vec())).unwrap();
    let mut actor = Character::new(&sprite, &desktop, (100, 120), None);
    actor.press((120, 130), ms(50));
    actor.release((122, 129), &desktop, ms(120));
    assert_eq!(actor.pose(), State::Walk(Right));
    assert_eq!(actor.position(), (100, 120));
    actor.press((120, 130), ms(150));
    actor.release((220, 230), &desktop, ms(170));
    let sample = actor.sample(&desktop, ms(1000)).unwrap();
    assert_eq!(actor.position(), (200, 220));
    assert!(sample.remaining.is_none());
}
