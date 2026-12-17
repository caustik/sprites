use serde_json::json;
use sprites::{Action, Desktop, Facing, Scene, Sprite, State};
use std::sync::Arc;
use std::time::Duration;

fn ms(t: u64) -> Duration {
    Duration::from_millis(t)
}

fn scene() -> Scene {
    Scene::new(Desktop::new([[0, 0, 900, 600]]).unwrap())
}

fn pack(meta: serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "SPRITE_META_DATA":meta,
        "SPRITE_STATE_DEFAULT":{"uri":"pip.png","cropW":"40","cropH":"35"}
    }))
    .unwrap()
}

fn simple(meta: serde_json::Value) -> Sprite {
    Sprite::from_bytes(&pack(meta), |_| Ok(include_bytes!("../examples/pip.png").to_vec())).unwrap()
}

#[test]
fn final_pose_and_fade_play_once_without_changing_shared_pixels() {
    let def = br#"{
        "SPRITE_META_DATA":{"flags":["doFadeOut"]},
        "SPRITE_STATE_DEFAULT":{"uri":"pip.png","cropW":"40","cropH":"35"},
        "SPRITE_STATE_DESTROY_RIGHT":{"isChain":"1","frameDelay":"200","cropY":"70"},
        "SPRITE_STATE_DESTROY_RIGHT_0":{"cropX":"0"},
        "SPRITE_STATE_DESTROY_RIGHT_1":{"cropX":"40"}
    }"#;
    let sprite = Sprite::from_bytes(def, |_| Ok(include_bytes!("../examples/pip.png").to_vec())).unwrap();
    let mut world = scene();
    let gone = world.add(&sprite, (30, 200), None, None);
    let other = world.add(&sprite, (220, 200), None, None);
    world.destroy(gone);
    assert_eq!(world.get(gone).unwrap().pose(), State::Destroy(Facing::Right));
    assert!(world.input(gone).is_none());
    world.advance(ms(240));
    world.destroy(gone);
    for (id, _, frame) in world.frames() {
        if id == gone {
            assert!((126..=128).contains(&frame.opacity));
        }
        if id == other {
            assert_eq!(frame.opacity, 255);
        }
    }
    world.advance(ms(400));
    assert!(world.get(gone).is_none());
    assert!(world.get(other).is_some());
}

#[test]
fn collection_plays_the_items_fade_instead_of_immediate_removal() {
    let collector = simple(json!({"flags":["isCollector"]}));
    let star = simple(json!({"flags":["isItem","doFadeOut"]}));
    let mut world = scene();
    let item = world.add(&star, (100, 80), None, None);
    world.add(&collector, (100, 80), None, None);
    world.advance(ms(160));
    assert!(world.get(item).unwrap().exiting());
    assert!(world.frames().next().unwrap().2.opacity < 255);
    world.advance(ms(400));
    assert_eq!(world.frames().count(), 1);
    assert!(world.get(item).is_none());
}

#[test]
fn a_full_cast_keeps_farewell_effects_without_admitting_extra_permanent_children() {
    let root = pack(json!({"spawn":[{"uri":"child.spi"},{"uri":"child.spi"},{"uri":"flash.spi"}]}));
    let sprite = Sprite::from_bytes(&root, |path| {
        Ok(match path {
            "child.spi" => pack(json!({})),
            "flash.spi" => {
                br#"{"SPRITE_STATE_DEFAULT":{"uri":"pip.png","cropW":"40","cropH":"35","autoClose":"1","frameDelay":"100"}}"#.to_vec()
            }
            _ => include_bytes!("../examples/pip.png").to_vec(),
        })
    })
    .unwrap();
    let mut world = scene();
    world.set_sprite_limit(1);
    let id = world.add(&sprite, (10, 10), None, None);
    world.destroy(id);
    world.advance(ms(0));
    assert_eq!(world.frames().count(), 2);
    world.advance(ms(100));
    assert_eq!(world.frames().count(), 1);
    assert!(!world.can_add(1));
}

#[test]
fn nested_children_use_relative_paths_signed_offsets_and_their_own_clock() {
    let root = pack(json!({"spawn":[{"uri":"fx/flash.spi","spawnX":"-8","spawnY":"3"}]}));
    let mut reads = Vec::new();
    let sprite = Sprite::from_bytes(&root, |path| {
        reads.push(path.to_owned());
        Ok(match path {
            "fx/flash.spi" => br#"{
                "SPRITE_META_DATA":{"spawn":[{"uri":"after.spi"}],"flags":["disablePhysics"]},
                "SPRITE_STATE_DEFAULT":{"uri":"pip.png","cropW":"40","cropH":"35","autoClose":"1","frameDelay":"100"}
            }"#
            .to_vec(),
            "fx/after.spi" => pack(json!({"flags":["disablePhysics"]})),
            "pip.png" | "fx/pip.png" => include_bytes!("../examples/pip.png").to_vec(),
            _ => panic!("unknown asset"),
        })
    })
    .unwrap();
    assert_eq!(reads.iter().filter(|p| *p == "fx/pip.png").count(), 1);
    let mut world = scene();
    world.advance(ms(10000));
    let id = world.add(&sprite, (70, 100), None, None);
    world.destroy(id);
    world.advance(ms(10000));
    let (child, position, _) = world.frames().next().unwrap();
    assert_ne!(child, id);
    assert_eq!(position, (62, 103));
    world.advance(ms(10090));
    assert!(world.get(child).is_some());
    world.advance(ms(10100));
    assert_eq!(world.frames().count(), 1);
    assert!(world.get(child).is_none());
    let id = world.add(&sprite, (70, 100), None, None);
    world.remove(id);
    world.advance(ms(10200));
    assert_eq!(world.frames().count(), 1);
}

#[test]
fn bursts_only_affect_nearby_characters_and_respect_mortality() {
    let root = pack(json!({"spawn":[{"uri":"flash.spi","spawnExplode":"1"}]}));
    let effect = Sprite::from_bytes(&root, |path| {
        Ok(match path {
            "flash.spi" => pack(json!({"flags":["disablePhysics"]})),
            _ => include_bytes!("../examples/pip.png").to_vec(),
        })
    })
    .unwrap();
    let mortal = simple(json!({"actions":["death"]}));
    let other = simple(json!({}));
    let mut world = scene();
    let id = world.add(&effect, (240, 400), None, None);
    let near = world.add(&mortal, (195, 400), None, None);
    let far = world.add(&mortal, (500, 400), None, None);
    let survivor = world.add(&other, (285, 400), None, None);
    world.destroy(id);
    world.advance(ms(0));
    world.advance(ms(48));
    assert!(world.get(near).is_none());
    assert!(world.get(far).is_some());
    let (x, y) = world.get(survivor).unwrap().position();
    assert!(x > 285 && y < 400);
}

#[test]
fn invalid_or_recursive_spawn_trees_never_escape_the_pack() {
    for name in ["../child.spi", "C:/child.spi", "loop.spi", "././loop.spi"] {
        let root = pack(json!({"spawn":[{"uri":name}]}));
        let mut reads = 0;
        let result = Sprite::from_bytes(&root, |uri| {
            Ok(match uri {
                "pip.png" => include_bytes!("../examples/pip.png").to_vec(),
                "loop.spi" => {
                    reads += 1;
                    root.clone()
                }
                _ => panic!("unexpected asset read"),
            })
        });
        assert!(result.is_err());
        assert_eq!(reads, usize::from(name.ends_with("loop.spi")));
    }
}

#[test]
fn a_tree_over_the_definition_budget_stops_before_opening_children() {
    let root = pack(json!({"spawn":vec![json!({"uri":"effect.spi"}); 64]}));
    let result = Sprite::from_bytes(&root, |uri| {
        assert_eq!(uri, "pip.png");
        Ok(include_bytes!("../examples/pip.png").to_vec())
    });
    assert!(result.is_err());
}

#[test]
fn a_late_pack_lives_through_duplication_then_releases_its_artwork() {
    let mut world = scene();
    world.advance(ms(12000));
    let pack = simple(json!({}));
    let original = world.add(&pack, (30, 200), None, None);
    drop(pack);
    let image = world.frames().next().unwrap().2.image;
    let pixels = Arc::downgrade(&image);
    world.perform(original, Action::Duplicate(1));
    world.remove(original);
    let (copy, _, frame) = world.frames().next().unwrap();
    assert!(Arc::ptr_eq(&image, &frame.image));
    drop(image);
    drop(frame);
    assert!(pixels.upgrade().is_some());
    world.remove(copy);
    assert!(pixels.upgrade().is_none());
}

#[test]
fn repeated_loads_release_parents_and_effects_on_the_same_clock() {
    let mut world = scene();
    let cycles = if std::env::var_os("SPRITES_SOAK").is_some() { 4096 } else { 4 };
    let start = std::time::Instant::now();
    for cycle in 0..cycles {
        let pip = Sprite::load("examples/pip.spr").unwrap();
        let id = world.add(&pip, (320, 100), None, Some(cycle));
        drop(pip);
        world.perform(id, Action::Duplicate(4));
        let parent = Arc::downgrade(&world.frames().next().unwrap().2.image);
        let ids: Vec<_> = world.frames().map(|(id, ..)| id).collect();
        assert_eq!(ids.len(), 5);
        for id in ids {
            world.destroy(id);
        }
        world.advance(ms(cycle * 1200 + 320));
        assert!(parent.upgrade().is_none());
        assert_eq!(world.frames().count(), 5);
        let effect = Arc::downgrade(&world.frames().next().unwrap().2.image);
        world.advance(ms((cycle + 1) * 1200));
        assert!(effect.upgrade().is_none());
        assert_eq!(world.frames().count(), 0);
        assert!(world.can_add(Scene::MAX_CHARACTERS));
    }
    println!("cycles: {cycles} loads with five farewells each in {:?}", start.elapsed());
}
