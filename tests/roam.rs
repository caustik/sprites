use std::time::Duration;

use sprites::{Character, Desktop, Sprite, State};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn pack(actions: &str, flags: &str) -> Sprite {
    let json = format!(
        r#"{{"SPRITE_META_DATA":{{"actions":[{actions}],"flags":[{flags}]}},"SPRITE_STATE_DEFAULT":{{"uri":"pip.png","cropW":"40","cropH":"35"}}}}"#
    );
    Sprite::from_bytes(json.as_bytes(), |_| Ok(include_bytes!("../examples/pip.png").to_vec())).unwrap()
}

#[test]
fn individual_paces_turn_hop_and_rest_at_the_same_times_on_different_displays() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let desktop = Desktop::new([[0, 0, 240, 260]]).unwrap();
    let floor = 260 - sprite.dimensions().1 as i32;
    let trajectory = |seed, interval| {
        let mut actor = Character::new(&sprite, &desktop, (20, floor), None);
        actor.set_roaming(Some(seed), Duration::ZERO);
        let mut states = Vec::new();
        for t in (0..60000).step_by(interval) {
            actor.sample(&desktop, ms(t)).unwrap();
            if t % 120 == 0 {
                states.push((actor.position(), actor.pose()));
            }
        }
        states
    };
    let trace = trajectory(1, 8);
    assert_eq!(trace, trajectory(1, 30));
    assert_ne!(trace, trajectory(2, 8));
    assert!(trace.iter().any(|(_, pose)| matches!(pose, State::Walk(_))));
    assert!(trace.iter().any(|((_, y), pose)| *y < floor - 20 && matches!(pose, State::Jump(_))));
    assert!(trace[50..].iter().any(|(_, pose)| matches!(pose, State::Stand(_))));
}

#[test]
fn flight_hovers_then_glides_and_can_be_switched_off_midair() {
    let sprite = pack(r#""fly""#, "");
    let desktop = Desktop::new([[0, 0, 1200, 900]]).unwrap();
    let mut actor = Character::new(&sprite, &desktop, (600, 300), None);
    actor.set_roaming(Some(8), Duration::ZERO);
    let hover = actor.sample(&desktop, ms(500)).unwrap();
    assert_eq!(actor.position(), (600, 300));
    assert!(hover.remaining.unwrap() > ms(500));
    for t in (500..=3400).step_by(10) {
        actor.sample(&desktop, ms(t)).unwrap();
    }
    assert!(matches!(actor.pose(), State::Fly(_)));
    assert_ne!(actor.position().0, 600);
    assert_ne!(actor.position().1, 300);
    actor.set_roaming(None, ms(3400));
    for t in (3400..=6000).step_by(10) {
        actor.sample(&desktop, ms(t)).unwrap();
    }
    assert_eq!(actor.position().1, 900 - sprite.dimensions().1 as i32);
    assert!(matches!(actor.pose(), State::Stand(_)));
}

#[test]
fn non_walkers_stay_where_they_landed_and_no_jump_walkers_turn_at_walls() {
    let desktop = Desktop::new([[0, 0, 180, 240]]).unwrap();
    for (action, flags, walk) in [("", "", false), (r#""walk""#, r#""disableJump""#, true)] {
        let sprite = pack(action, flags);
        let floor = 240 - sprite.dimensions().1 as i32;
        let mut actor = Character::new(&sprite, &desktop, (30, floor), None);
        actor.set_roaming(Some(111), Duration::ZERO);
        assert_eq!(actor.roaming(), walk);
        let mut previous = 30;
        let mut directions = [false; 2];
        for t in (0..30000).step_by(32) {
            actor.sample(&desktop, ms(t)).unwrap();
            let (x, y) = actor.position();
            assert_eq!(y, floor);
            directions[0] |= x < previous;
            directions[1] |= x > previous;
            previous = x;
        }
        assert_eq!(directions, [walk; 2]);
    }
}

#[test]
fn holding_overrides_roaming_and_a_drop_buys_a_pause() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let desktop = Desktop::new([[0, 0, 500, 300]]).unwrap();
    let floor = 300 - sprite.dimensions().1 as i32;
    let mut actor = Character::new(&sprite, &desktop, (10, floor), None);
    actor.set_roaming(Some(6), ms(0));
    actor.press((20, floor + 10), ms(0));
    actor.drag((190, 50), &desktop, ms(100));
    actor.sample(&desktop, ms(5500)).unwrap();
    assert_eq!(actor.position(), (180, 40));
    actor.release((190, 50), &desktop, ms(5510));
    for t in (5510..6900).step_by(16) {
        actor.sample(&desktop, ms(t)).unwrap();
    }
    assert_eq!(actor.position(), (180, floor));
    assert!(matches!(actor.pose(), State::Stand(_)));
}
