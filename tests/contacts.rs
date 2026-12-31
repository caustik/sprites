//! Synthetic masks exercise the same decoder, pose selection and simulation as the desktop.

use std::io::Cursor;
use std::time::Duration;

use image::{ImageFormat, Rgba, RgbaImage};
use serde_json::{Value, json};
use sprites::{Action, Desktop, Gravity, Scene, ScreenEdges, Sprite, Window};

fn pack(rows: &[&str], definition: Value) -> anyhow::Result<Sprite> {
    let image = RgbaImage::from_fn(rows[0].len() as u32, rows.len() as u32, |x, y| match rows[y as usize].as_bytes()[x as usize] {
        b'#' => Rgba([255; 4]),
        b'+' => Rgba([0, 255, 0, 255]),
        _ => Rgba([0; 4]),
    });
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png)?;
    Sprite::from_bytes(definition.to_string().as_bytes(), |_| Ok(bytes.get_ref().clone()))
}

fn dot() -> Sprite {
    pack(&["#"], json!({"SPRITE_STATE_DEFAULT":{"uri":"dot.png"}})).unwrap()
}

fn world() -> Scene {
    Scene::new(Desktop::new([[0, 0, 300, 200]]).unwrap())
}

fn advance(scene: &mut Scene, start: u64, stop: u64) {
    for t in (start..=stop).step_by(8) {
        scene.advance(Duration::from_millis(t));
    }
}

#[test]
fn diagonal_throws_hit_the_face_crossed_first_even_on_narrow_windows() {
    let grain = dot();
    for (at, expected) in [
        ((94, 96), (99, 104)),    // left edge, after crossing the empty air above it
        ((96, 94), (104, 99)),    // top edge
        ((174, 96), (182, 99)),   // clips the last few pixels of the ledge
        ((178, 96), (186, 104)),  // clears the corner entirely
        ((174, 104), (182, 112)), // interior can always leave
    ] {
        let window = Window { id: 1, solid: true, bounds: [100, 100, 180, 110] };
        let mut scene = Scene::new(Desktop::new([[0, 0, 300, 200]]).unwrap().with_windows(vec![window]));
        scene.set_gravity(Gravity::Off);
        let start = (at.0 - 40, at.1 - 40);
        let id = scene.add(&grain, start, None, None);
        let (actor, desktop) = scene.input(id).unwrap();
        actor.press(start, Duration::ZERO);
        actor.release(at, desktop, Duration::from_millis(40));
        scene.advance(Duration::from_millis(48));
        assert_eq!(scene.get(id).unwrap().position(), expected, "from {at:?}");
    }
}

#[test]
fn raising_a_window_lifts_the_whole_stack_but_lowering_it_leaves_everyone_in_free_fall() {
    let brick = pack(&["####"; 4], json!({"SPRITE_STATE_DEFAULT":{"uri":"block.png"}})).unwrap();
    let desktop =
        |y| Desktop::new([[0, 0, 300, 200]]).unwrap().with_windows(vec![Window { id: 1, solid: true, bounds: [60, y, 220, 190] }]);
    for reverse in [false, true] {
        let mut scene = Scene::new(desktop(150));
        let mut heights = [146, 120, 100, 80, 60, 40];
        if reverse {
            heights.reverse();
        }
        let mut tower = heights.map(|y| scene.add(&brick, (110, y), None, None));
        if reverse {
            tower.reverse();
        }
        let positions = |scene: &Scene| tower.map(|id| scene.get(id).unwrap().position());
        let stacked = |y| std::array::from_fn(|i| (110, y - 4 * (i as i32 + 1)));
        advance(&mut scene, 0, 1500);
        assert_eq!(positions(&scene), stacked(150));
        scene.relayout(desktop(90));
        assert_eq!(positions(&scene), stacked(90));
        advance(&mut scene, 1504, 1704);
        assert_eq!(positions(&scene), stacked(90));
        scene.relayout(desktop(150));
        assert_eq!(positions(&scene), stacked(90));
        advance(&mut scene, 1712, 1800);
        assert!((86..146).contains(&positions(&scene)[0].1));
        assert_eq!(positions(&scene), stacked(positions(&scene)[0].1 + 4));
        for t in (1808..=3504).step_by(8) {
            scene.advance(Duration::from_millis(t));
            assert!(positions(&scene)[5].1 >= 66, "a rebound shouldn't lift the top above its starting height");
        }
        assert_eq!(positions(&scene), stacked(150));
    }
}

#[test]
fn holes_stay_open_after_color_keying_mirroring_and_integer_enlargement() {
    let fork = pack(
        &["#++##", "#++##"],
        json!({
            "SPRITE_STATE_DEFAULT":{"uri":"fork.png", "flipX":"1", "transparent":"00FF00", "sizeMultiplier":"2"}
        }),
    )
    .unwrap();
    assert_eq!(fork.dimensions(), (10, 4));
    let grain = dot();
    for (offset, y) in [(0, 195), (3, 195), (4, 199), (7, 199), (8, 195), (9, 195)] {
        let mut scene = world();
        scene.add(&fork, (100, 196), None, None);
        let id = scene.add(&grain, (100 + offset, 60), None, None);
        advance(&mut scene, 0, 1200);
        assert_eq!(scene.get(id).unwrap().position(), (100 + offset, y));
    }
}

#[test]
fn authored_rectangles_override_art_and_use_the_effective_pixel_scale() {
    let grain = dot();
    for (multiplier, divider, scale) in [("1", "1", 1), ("3", "1", 3), ("1", "4", 1)] {
        let base = pack(
            &[".######.", ".######.", ".######."],
            json!({
                "SPRITE_STATE_DEFAULT":{"uri":"box.png", "sizeMultiplier":multiplier, "sizeDivider":divider,
                    "fixtures":[{"x":"0","y":"1","w":"2","h":"2"},{"x":"5","y":"0","w":"1","h":"3"}]},
                "SPRITE_STATE_STAND_RIGHT":{"flipX":"1"}
            }),
        )
        .unwrap();
        assert_eq!(base.dimensions(), ((6 * scale) as u32, (3 * scale) as u32));
        for (x, height) in [(0, 2), (2 * scale - 1, 2), (2 * scale, 0), (5 * scale - 1, 0), (5 * scale, 3)] {
            let mut scene = world();
            scene.add(&base, (100, 200 - 3 * scale), None, None);
            let id = scene.add(&grain, (100 + x, 20), None, None);
            advance(&mut scene, 0, 1200);
            assert_eq!(scene.get(id).unwrap().position(), (100 + x, 199 - height * scale));
        }
    }
}

#[test]
fn invalid_fixtures_fail_at_load_time() {
    for fixtures in [
        json!({"x":"0","y":"0","w":"2","h":"1"}),
        json!([{"x":"0","y":"0","w":"2","h":"0"}]),
        json!([{"x":"0","y":"0","w":"-2","h":"1"}]),
        json!([{"x":"0","w":"1","h":"1"}]),
    ] {
        assert!(pack(&["#"], json!({"SPRITE_STATE_DEFAULT":{"uri":"bad.png","fixtures":fixtures}})).is_err());
    }
}

#[test]
fn a_sleeping_stack_wakes_when_the_support_frame_disappears() {
    let base = pack(
        &["##..#...", "##..#..."],
        json!({
            "SPRITE_STATE_DEFAULT":{"uri":"step.png","cropW":"4","isChain":"1","frameDelay":"1000"},
            "SPRITE_STATE_DEFAULT_0":{"cropX":"0"},
            "SPRITE_STATE_DEFAULT_1":{"cropX":"4"}
        }),
    )
    .unwrap();
    let grain = dot();
    let mut scene = world();
    let first = scene.add(&base, (100, 198), None, None);
    let second = scene.add(&grain, (101, 40), None, None);
    advance(&mut scene, 0, 896);
    assert_eq!(scene.get(second).unwrap().position(), (101, 197));
    assert!(scene.available(second, Action::Jump));
    advance(&mut scene, 904, 1400);
    assert_eq!(scene.get(first).unwrap().position(), (100, 198));
    assert_eq!(scene.get(second).unwrap().position(), (101, 199));
}

#[test]
fn a_fast_collector_can_cross_a_transparent_tunnel_or_hit_a_single_pixel() {
    // Leave one extra row for gravity during the sweep.
    let tunnel = pack(
        &["################", "................", "................", "################"],
        json!({
            "SPRITE_META_DATA":{"flags":["isItem"]}, "SPRITE_STATE_DEFAULT":{"uri":"item.png"}
        }),
    )
    .unwrap();
    let collector = pack(
        &["#"],
        json!({
            "SPRITE_META_DATA":{"flags":["isCollector"]}, "SPRITE_STATE_DEFAULT":{"uri":"dot.png"}
        }),
    )
    .unwrap();
    for (y, hit) in [(196, true), (197, false), (199, true)] {
        let mut scene = world();
        let id = scene.add(&tunnel, (101, 196), None, None);
        let fox = scene.add(&collector, (0, y), None, None);
        let (body, desktop) = scene.input(fox).unwrap();
        body.press((0, y), Duration::ZERO);
        body.release((100, y), desktop, Duration::from_millis(1));
        scene.advance(Duration::from_millis(16));
        assert_eq!(scene.get(id).is_none(), hit);
    }
}

#[test]
fn a_character_can_land_inside_a_gap_between_two_fixtures() {
    let shelf = pack(
        &["##", "##", "##", "##", "##", "##", "##", "##", "##", "##"],
        json!({
            "SPRITE_STATE_DEFAULT":{"uri":"shelf.png",
                "fixtures":[{"x":"0","y":"0","w":"2","h":"1"},{"x":"0","y":"9","w":"2","h":"1"}]}
        }),
    )
    .unwrap();
    let grain = dot();
    let mut scene = world();
    scene.add(&shelf, (100, 190), None, None);
    let dot = scene.add(&grain, (100, 193), None, None);
    advance(&mut scene, 0, 500);
    assert_eq!(scene.get(dot).unwrap().position(), (100, 198));
    scene.add(&grain, (240, 0), None, None);
    advance(&mut scene, 504, 1200);
    assert_eq!(scene.get(dot).unwrap().position(), (100, 198));
}

#[test]
fn animation_alone_can_trigger_a_pickup_in_a_sleeping_scene() {
    let collector = pack(
        &["#.##"],
        json!({
            "SPRITE_META_DATA":{"flags":["isCollector"]},
            "SPRITE_STATE_DEFAULT":{"uri":"grow.png","cropW":"2","isChain":"1","frameDelay":"197"},
            "SPRITE_STATE_DEFAULT_0":{"cropX":"0"},
            "SPRITE_STATE_DEFAULT_1":{"cropX":"2"}
        }),
    )
    .unwrap();
    let item = pack(
        &["#"],
        json!({
            "SPRITE_META_DATA":{"flags":["isItem"]}, "SPRITE_STATE_DEFAULT":{"uri":"dot.png"}
        }),
    )
    .unwrap();
    let mut scene = world();
    scene.add(&collector, (50, 199), None, None);
    let id = scene.add(&item, (51, 199), None, None);
    scene.advance(Duration::from_millis(197));
    assert!(scene.get(id).is_some());
    // A frame change between physics steps must still wake the next step.
    assert_eq!(scene.frames().next().unwrap().2.remaining, Some(Duration::from_millis(3)));
    scene.advance(Duration::from_millis(200));
    assert!(scene.get(id).is_none());
}

fn bobbing_base(drop: usize, scale: i32, delay: u64) -> Sprite {
    let mut rows = vec!["#."; drop];
    rows.extend(["##", "##"]);
    pack(
        &rows,
        json!({
            "SPRITE_STATE_DEFAULT":{"uri":"bob.png","cropW":"1","sizeMultiplier":scale.to_string(),"isChain":"1","frameDelay":delay.to_string()},
            "SPRITE_STATE_DEFAULT_0":{"cropX":"0"},
            "SPRITE_STATE_DEFAULT_1":{"cropX":"1"}
        }),
    )
    .unwrap()
}

#[test]
fn one_authored_pixel_of_idle_motion_does_not_shake_the_stack() {
    let grain = dot();
    for scale in [1, 3] {
        let base = bobbing_base(1, scale, 160);
        let mut scene = world();
        let top = 200 - base.dimensions().1 as i32;
        scene.add(&base, (100, top), None, None);
        let rider = scene.add(&grain, (100, 40), None, None);
        advance(&mut scene, 0, 1200);
        for t in (1208..3600).step_by(8) {
            scene.advance(Duration::from_millis(t));
            assert_eq!(scene.get(rider).unwrap().position(), (100, top - 1));
            assert!(scene.available(rider, Action::Jump));
        }
    }
}

#[test]
fn a_retreating_idle_frame_releases_the_passenger_to_gravity() {
    let grain = dot();
    for scale in [1, 3] {
        for drop in 2..=4 {
            let base = bobbing_base(drop, scale, 1000);
            let mut scene = world();
            let top = 200 - base.dimensions().1 as i32;
            scene.add(&base, (100, top), None, None);
            let rider = scene.add(&grain, (100, 40), None, None);
            let y = |scene: &Scene| scene.get(rider).unwrap().position().1;
            let start = top - 1;
            let end = start + drop as i32 * scale;
            advance(&mut scene, 0, 992);
            assert_eq!(y(&scene), start);
            assert!(scene.available(rider, Action::Jump));

            scene.advance(Duration::from_millis(1000));
            assert_eq!(y(&scene), start);
            assert!(!scene.available(rider, Action::Jump));
            advance(&mut scene, 1008, 1032);
            assert!(start < y(&scene) && y(&scene) < end);
            advance(&mut scene, 1040, 1200);
            assert_eq!(y(&scene), end);
            assert!(scene.available(rider, Action::Jump));
        }
    }
}

#[test]
fn a_fast_wrap_can_collect_at_both_edges_but_never_across_the_middle() {
    let make = |flag: &str| {
        pack(
            &["#"],
            json!({
                "SPRITE_META_DATA":{"flags":[flag]}, "SPRITE_STATE_DEFAULT":{"uri":"dot.png"}
            }),
        )
        .unwrap()
    };
    let collector = make("isCollector");
    let item = make("isItem");
    for vertical in [false, true] {
        let mut scene = world();
        scene.set_gravity(Gravity::Off);
        scene.set_screen_edges(ScreenEdges::Wrap);
        let end = if vertical { 200 } else { 300 };
        let at = |n| if vertical { (50, n) } else { (n, 50) };
        let fox = scene.add(&collector, at(end - 32), None, None);
        let (body, desktop) = scene.input(fox).unwrap();
        body.press(at(end - 32), Duration::ZERO);
        body.release(at(end - 8), desktop, Duration::from_millis(8));
        let [exit, middle, entry] = [end - 2, end / 2, 2].map(|coord| scene.add(&item, at(coord), None, None));
        scene.advance(Duration::from_millis(16));
        assert_eq!(scene.get(fox).unwrap().position(), at(10));
        assert!(scene.get(exit).is_none());
        assert!(scene.get(middle).is_some());
        assert!(scene.get(entry).is_none());
    }
}
