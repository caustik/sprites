use sprites::{Character, Controls, Desktop, Facing, Scene, Sprite, State, Window};
use std::time::Duration;

fn layout(windows: &[Window]) -> Desktop {
    Desktop::new([[-500, -400, 500, 400]]).unwrap().with_windows(windows.to_vec())
}

const LEDGE: Window = Window { id: 1, bounds: [-300, -120, 300, 200], solid: true };

#[test]
fn a_window_relocated_from_an_unplugged_display_does_not_sweep_across_the_surviving_one() {
    let pip = Sprite::load("examples/pip.spr").unwrap();
    let main = [0, 0, 800, 600];
    let original = Desktop::new([[-800, 0, 0, 600], main]).unwrap().with_windows(vec![Window { bounds: [-740, 100, -240, 560], ..LEDGE }]);
    let mut scene = Scene::new(original);
    let position = (320, 300);
    let id = scene.add(&pip, position, None, None);
    scene.relayout(Desktop::new([main]).unwrap().with_windows(vec![Window { bounds: [180, 100, 680, 560], ..LEDGE }]));
    assert_eq!(scene.get(id).unwrap().position(), position);
    scene.advance(Duration::from_millis(100));
    assert!(scene.get(id).unwrap().position().1 > position.1);
}

#[test]
fn unplugging_a_display_mid_drag_does_not_throw_the_character() {
    let pip = Sprite::load("examples/pip.spr").unwrap();
    let main = [0, 0, 800, 600];
    let time = Duration::from_millis;
    for paused in [true, false] {
        let mut world = Scene::new(Desktop::new([[-800, -100, 0, 500], main]).unwrap());
        let id = world.add(&pip, (-470, 100), None, None);
        let (actor, desktop) = world.input(id).unwrap();
        actor.press((-460, 110), time(0));
        actor.drag((-400, 110), desktop, time(16));
        let remaining = Desktop::new([main]).unwrap();
        if paused {
            world.relayout_paused(remaining);
        } else {
            world.relayout(remaining);
        }
        let (actor, desktop) = world.input(id).unwrap();
        actor.release((10, 110), desktop, time(32));
        world.advance(time(128));
        let (x, y) = world.get(id).unwrap().position();
        assert_eq!(x, 0);
        assert!(y > 100);
    }
}

#[test]
fn a_change_in_monitor_enumeration_order_does_not_interrupt_a_rising_ledge() {
    let pip = Sprite::load("examples/pip.spr").unwrap();
    let main = [-500, -400, 500, 400];
    let secondary = [500, 0, 900, 650];
    let mut world = Scene::new(Desktop::new([main, secondary]).unwrap().with_windows(vec![LEDGE]));
    let height = pip.dimensions().1 as i32;
    let id = world.add(&pip, (-100, -120 - height), None, None);
    world.advance(Duration::from_secs(1));
    let higher = Window { bounds: [-300, -210, 300, 110], ..LEDGE };
    world.relayout(Desktop::new([secondary, main]).unwrap().with_windows(vec![higher]));
    assert_eq!(world.get(id).unwrap().position(), (-100, -210 - height));
}

#[test]
fn a_paused_scene_ignores_window_motion_then_rechecks_the_new_support() {
    let pip = Sprite::load("examples/pip.spr").unwrap();
    let mut scene = Scene::new(layout(&[LEDGE]));
    let at = (-100, -120 - pip.dimensions().1 as i32);
    let id = scene.add(&pip, at, None, None);
    scene.advance(Duration::from_secs(1));
    let pose = scene.get(id).unwrap().pose();
    scene.relayout_paused(layout(&[Window { bounds: [-300, -220, 300, 200], ..LEDGE }]));
    scene.relayout_paused(layout(&[]));
    assert_eq!(scene.get(id).unwrap().position(), at);
    assert_eq!(scene.get(id).unwrap().pose(), pose);
    scene.advance(Duration::from_millis(1100));
    assert!(scene.get(id).unwrap().position().1 > at.1);
}

fn settle(actor: &mut Character, desktop: &Desktop, from: u64) {
    for tick in 0..=80 {
        actor.sample(desktop, Duration::from_millis(from + tick * 25)).unwrap();
    }
}

#[test]
fn only_exposed_spans_are_solid_and_a_window_cannot_trap_its_contents() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let height = sprite.dimensions().1 as i32;
    let cover = Window { id: 2, bounds: [-100, -240, 100, 240], solid: true };
    let desktop = layout(&[cover, LEDGE]);
    for (x, y, floor) in [(-200, -350, -120), (180, -350, -120), (0, -350, -240), (0, -200, 400), (180, -80, 400)] {
        let mut actor = Character::new(&sprite, &desktop, (x, y), None);
        settle(&mut actor, &desktop, 0);
        assert_eq!(actor.position(), (x, floor - height));
    }
    let maximized = layout(&[Window { solid: false, bounds: [-500, -400, 500, 400], ..cover }, LEDGE]);
    let mut actor = Character::new(&sprite, &maximized, (0, -350), None);
    settle(&mut actor, &maximized, 0);
    assert_eq!(actor.position(), (0, 400 - height));
}

#[test]
fn a_sliding_ledge_leaves_the_sprite_in_place_until_it_loses_support() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let desktop = layout(&[LEDGE]);
    let shifted = layout(&[Window { bounds: [-240, -120, 360, 200], ..LEDGE }]);
    let pulled = layout(&[Window { bounds: [-100, -120, 500, 200], ..LEDGE }]);
    let start = (-180, -120 - sprite.dimensions().1 as i32);
    let mut actor = Character::new(&sprite, &desktop, start, None);
    actor.relayout(&desktop, &shifted, Duration::ZERO);
    assert_eq!(actor.position(), start);
    assert_eq!(actor.pose(), State::Stand(Facing::Right));
    actor.relayout(&shifted, &pulled, Duration::from_secs(1));
    assert_eq!(actor.position(), start);
    assert_eq!(actor.pose(), State::Jump(Facing::Right));
    settle(&mut actor, &pulled, 1000);
    assert_eq!(actor.position(), (-180, 367));
}

#[test]
fn pulling_away_a_ledge_preserves_a_walkers_own_momentum() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut scene = Scene::new(layout(&[LEDGE]));
    let fox = scene.add(&sprite, (-180, -153), None, None);
    scene.control(Some((fox, Controls { right: true, ..Default::default() })));
    scene.advance(Duration::from_millis(220));
    let before = scene.get(fox).unwrap().position();
    assert!(before.0 > -180);
    scene.control(None);
    scene.relayout(layout(&[Window { bounds: [0, -120, 600, 200], ..LEDGE }]));
    assert_eq!(scene.get(fox).unwrap().position(), before);
    scene.advance(Duration::from_millis(340));
    let after = scene.get(fox).unwrap().position();
    assert!(after.0 > before.0 + 15 && after.0 < 0);
    assert!(after.1 > before.1);
}

#[test]
fn a_lowered_window_can_catch_a_falling_sprite_again() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let desktop = layout(&[LEDGE]);
    let moved = layout(&[Window { bounds: [-240, 40, 360, 360], ..LEDGE }]);
    let mut actor = Character::new(&sprite, &desktop, (-180, -153), None);
    actor.relayout(&desktop, &moved, Duration::ZERO);
    assert_eq!(actor.position(), (-180, -153));
    actor.sample(&moved, Duration::from_millis(140)).unwrap();
    assert!((-152..0).contains(&actor.position().1));
    settle(&mut actor, &moved, 140);
    assert_eq!(actor.position(), (-180, 7));
    let empty = layout(&[]);
    actor.relayout(&moved, &empty, Duration::from_millis(2140));
    assert_eq!(actor.pose(), State::Jump(Facing::Right));
}

#[test]
fn outward_sweeps_push_only_along_the_contact_normal() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let desktop = layout(&[LEDGE]);
    for (start, bounds, expected) in [
        ((0, -153), [-270, -195, 330, 125], (0, -228)),
        ((0, -176), [-300, -195, 300, 200], (0, -228)),
        ((-380, -50), [-400, -100, 200, 220], (-438, -50)),
        ((320, 30), [-180, -140, 420, 180], (420, 30)),
        ((100, 245), [-300, -20, 300, 300], (100, 300)),
        ((15, 0), [-130, -140, 470, 180], (15, 0)),
        ((-380, -50), [-300, -195, 300, 125], (-380, -50)),
        // The right edge only pushes until the top slides past the feet (153 of 270 pixels).
        ((350, 0), [-20, 150, 470, 320], (396, 0)),
    ] {
        let mut actor = Character::new(&sprite, &desktop, start, None);
        actor.relayout(&desktop, &layout(&[Window { bounds, ..LEDGE }]), Duration::ZERO);
        assert_eq!(actor.position(), expected, "from {start:?} against {bounds:?}");
    }
}

#[test]
fn hidden_new_or_maximized_edges_cannot_sweep_and_grabs_take_precedence() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let cover = Window { id: 2, bounds: [-110, -260, 100, 240], solid: false };
    let raised = Window { bounds: [-300, -210, 300, 110], ..LEDGE };
    let origin = (0, -153);
    for (before, after) in [
        (vec![], vec![raised]),
        (vec![cover, LEDGE], vec![raised]),
        (vec![LEDGE], vec![cover, raised]),
        (vec![LEDGE], vec![Window { solid: false, ..raised }]),
        (vec![LEDGE], vec![Window { id: 3, ..raised }]),
    ] {
        let desktop = layout(&before);
        let mut actor = Character::new(&sprite, &desktop, origin, None);
        actor.relayout(&desktop, &layout(&after), Duration::ZERO);
        assert_eq!(actor.position(), origin);
    }
    let desktop = layout(&[LEDGE]);
    let mut actor = Character::new(&sprite, &desktop, origin, None);
    actor.press(origin, Duration::ZERO);
    actor.relayout(&desktop, &layout(&[raised]), Duration::ZERO);
    assert_eq!(actor.position(), origin);
}

#[test]
fn side_and_bottom_contacts_repel_incoming_throws_but_let_sprites_leave() {
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let desktop = layout(&[LEDGE]);
    for (start, end) in [((-440, -50), (-375, -50)), ((400, -50), (340, -50)), ((0, 320), (0, 260)), ((185, -50), (245, -50))] {
        let mut actor = Character::new(&sprite, &desktop, start, None);
        actor.press(start, Duration::ZERO);
        actor.release(end, &desktop, Duration::from_millis(40));
        actor.sample(&desktop, Duration::from_millis(140)).unwrap();
        let (x, y) = actor.position();
        match start.0 {
            -440 => assert!(x < -338 && actor.pose() == State::Jump(Facing::Left)),
            400 => assert!(x > 300 && actor.pose() == State::Jump(Facing::Right)),
            0 => assert!(y > 200),
            _ => assert!(x > 300),
        }
    }
}

#[test]
fn stationary_previews_and_packs_that_opt_out_ignore_ledges() {
    let sprite = Sprite::from_bytes(
        br#"{"SPRITE_META_DATA":{"flags":["disableWindowCollide"]},"SPRITE_STATE_DEFAULT":{"uri":"pip.png","cropW":"40","cropH":"35"}}"#,
        |_| Ok(include_bytes!("../examples/pip.png").to_vec()),
    )
    .unwrap();
    let desktop = layout(&[LEDGE]);
    let mut actor = Character::new(&sprite, &desktop, (-120, -300), None);
    let raised = layout(&[Window { bounds: [-300, -340, 300, -20], ..LEDGE }]);
    actor.relayout(&desktop, &raised, Duration::ZERO);
    assert_eq!(actor.position(), (-120, -300));
    settle(&mut actor, &desktop, 0);
    assert_eq!(actor.position().1, 400 - sprite.dimensions().1 as i32);
    let sprite = Sprite::load("examples/pip.spr").unwrap();
    let mut preview = Character::new(&sprite, &desktop, (100, -120 - sprite.dimensions().1 as i32), Some(State::Default));
    let before = preview.position();
    let empty = layout(&[]);
    preview.relayout(&desktop, &empty, Duration::ZERO);
    settle(&mut preview, &empty, 0);
    assert_eq!(preview.position(), before);
}
