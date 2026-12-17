use std::io::Cursor;
use std::time::Duration;

use image::codecs::gif::GifEncoder;
use image::{Delay, Frame, ImageFormat, Rgba, RgbaImage};
use serde_json::json;
use sprites::Facing::{Left, Right};
use sprites::{Sprite, State};

const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
const BLUE: Rgba<u8> = Rgba([0, 0, 255, 255]);
const CLEAR: Rgba<u8> = Rgba([0; 4]);

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn encoded(row: &[Rgba<u8>], format: ImageFormat) -> Vec<u8> {
    let image = RgbaImage::from_fn(row.len() as u32, 1, |x, _| row[x as usize]);
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

#[test]
fn optional_credits_preserve_order_unicode_and_partial_entries() {
    let load = |credits| {
        let definition = json!({
            "SPRITE_META_DATA": {"credits":credits},
            "SPRITE_STATE_DEFAULT":{"uri":"one.png"}
        });
        Sprite::from_bytes(definition.to_string().as_bytes(), |_| Ok(encoded(&[RED], ImageFormat::Png))).unwrap()
    };
    let sprite = load(json!([
        {"description":"  星 & Moon  ","url":"https://example.org/?one=1&two=2"},
        null, 1, {}, {"description":true,"url":false},
        {"description":"Sheet by Fox"},
        {"url":"http://example.org/"}
    ]));
    let credits: Vec<_> = sprite.credits().iter().map(|c| (c.description.as_str(), c.url.as_str())).collect();
    assert_eq!(credits, [("星 & Moon", "https://example.org/?one=1&two=2"), ("Sheet by Fox", ""), ("", "http://example.org/")]);
    assert!(load(json!("unexpected")).credits().is_empty());
}

#[test]
fn chains_restart_from_the_head_and_instances_keep_their_own_time() {
    let definition = json!({
        "SPRITE_STATE_DEFAULT": {"uri":"sheet.png","cropW":"1","frameDelay":"50"},
        "SPRITE_STATE_WALK_LEFT": {"isChain":"1","frameDelay":"80"},
        "SPRITE_STATE_WALK_LEFT_0": {"cropX":"1","frameDelay":"20"},
        "SPRITE_STATE_WALK_LEFT_1": {},
        "SPRITE_STATE_STAND_RIGHT": {"usePrevious":"1"}
    });
    let mut reads = 0;
    let sprite = Sprite::from_bytes(definition.to_string().as_bytes(), |uri| {
        assert_eq!(uri, "sheet.png");
        reads += 1;
        Ok(encoded(&[RED, BLUE], ImageFormat::Png))
    })
    .unwrap();
    assert_eq!(reads, 1);
    let mut walker = sprite.play(State::Run(Left));
    let still = sprite.play(State::Fly(Right));
    assert_eq!(walker.sample(ms(19)).unwrap().image[(0, 0)], BLUE);
    assert_eq!(walker.sample(ms(20)).unwrap().image[(0, 0)], RED);
    walker.select(State::Walk(Left), ms(25));
    walker.select(State::Stand(Right), ms(30));
    walker.select(State::Jump(Left), ms(35));
    assert_eq!(walker.sample(ms(99)).unwrap().remaining, Some(ms(1)));
    assert_eq!(walker.sample(ms(100_000)).unwrap().image[(0, 0)], BLUE);
    assert_eq!(still.sample(ms(100_000)).unwrap().image[(0, 0)], RED);
    assert_eq!(still.sample(ms(0)).unwrap().remaining, None);
    walker.select(State::Default, ms(100_010));
    walker.select(State::Walk(Left), ms(100_050));
    assert_eq!(walker.sample(ms(100_060)).unwrap().remaining, Some(ms(10)));
}

#[test]
fn final_chain_item_can_close_the_pose_or_keep_the_previous_one() {
    let definition = json!({
        "SPRITE_STATE_DEFAULT": {"uri":"sheet.png","cropW":"1","frameDelay":"50"},
        "SPRITE_STATE_WALK_RIGHT": {"isChain":"1"},
        "SPRITE_STATE_WALK_RIGHT_0": {"cropX":"1"},
        "SPRITE_STATE_WALK_RIGHT_1": {"autoClose":"1"},
        "SPRITE_STATE_STAND_RIGHT": {"isChain":"1"},
        "SPRITE_STATE_STAND_RIGHT_0": {"usePrevious":"1"}
    });
    let sprite = Sprite::from_bytes(definition.to_string().as_bytes(), |_| Ok(encoded(&[RED, BLUE], ImageFormat::Png))).unwrap();
    let mut player = sprite.play(State::Walk(Right));
    player.select(State::Stand(Right), ms(20));
    assert_eq!(player.sample(ms(49)).unwrap().image[(0, 0)], BLUE);
    assert_eq!(player.sample(ms(99)).unwrap().image[(0, 0)], RED);
    assert!(player.sample(ms(100)).is_none());
}

#[test]
fn thumbnails_prefer_a_complete_visible_preview_then_the_default_pose() {
    let definition = json!({
        "SPRITE_STATE_DEFAULT": {"uri":"sheet.png","cropW":"1"},
        "SPRITE_STATE_WALK_RIGHT": {"isChain":"1","offsX":"2"},
        "SPRITE_STATE_WALK_RIGHT_0": {"cropX":"1"},
        "SPRITE_STATE_WALK_RIGHT_1": {"cropX":"2","cropW":"3","flipX":"1"},
        "SPRITE_STATE_WALK_RIGHT_2": {"cropX":"2","cropW":"3"}
    });
    let pixels = [RED, CLEAR, RED, CLEAR, BLUE];
    let sprite = Sprite::from_bytes(definition.to_string().as_bytes(), |_| Ok(encoded(&pixels, ImageFormat::Png))).unwrap();
    assert_eq!(sprite.dimensions(), (5, 1));
    let still = sprite.thumbnail(256).unwrap();
    assert_eq!(still.dimensions(), (3, 1));
    assert_eq!(still.pixels().copied().collect::<Vec<_>>(), [BLUE, CLEAR, RED]);
    assert_eq!(sprite.thumbnail(3).unwrap(), still);
    assert_eq!(sprite.thumbnail(2).unwrap(), RgbaImage::from_pixel(1, 1, RED));
    assert!(sprite.thumbnail(0).is_none());
    assert_eq!(sprite.preview().sample(ms(0)).image.dimensions(), (5, 1));
}

#[test]
fn a_thumbnail_never_resamples_or_cuts_through_visible_pixels() {
    for factor in [1, 2] {
        let definition = json!({"SPRITE_STATE_DEFAULT":{"uri":"art.png","sizeMultiplier":factor.to_string()}});
        let sprite = Sprite::from_bytes(definition.to_string().as_bytes(), |_| {
            Ok(encoded(&[CLEAR, RED, Rgba([0, 0, 255, 128]), CLEAR], ImageFormat::Png))
        })
        .unwrap();
        let edge = factor * 2;
        assert!(sprite.thumbnail(edge - 1).is_none());
        let still = sprite.thumbnail(1024).unwrap();
        assert_eq!(still.dimensions(), (edge, factor));
        assert_eq!(still, *sprite.preview().sample(ms(0)).image);
        assert_eq!(still[(edge - 1, 0)], Rgba([0, 0, 128, 128]));
    }
}

#[test]
fn a_one_shot_thumbnail_uses_the_peak_of_the_effect_even_if_only_the_tail_fits() {
    for once in ["0", "1"] {
        let definition = json!({
            "SPRITE_STATE_DEFAULT":{"uri":"sheet.png", "isChain":"1", "autoClose":once},
            "SPRITE_STATE_DEFAULT_0":{"cropW":"1"},
            "SPRITE_STATE_DEFAULT_1":{"cropW":"2"},
            "SPRITE_STATE_DEFAULT_2":{"cropX":"1","cropW":"1"}
        });
        let sprite = Sprite::from_bytes(definition.to_string().as_bytes(), |_| Ok(encoded(&[RED, BLUE], ImageFormat::Png))).unwrap();
        assert_eq!(sprite.thumbnail(2).unwrap().dimensions(), (2, 1));
        let small = sprite.thumbnail(1);
        if once == "1" {
            assert!(small.is_none());
        } else {
            assert_eq!(small.unwrap()[(0, 0)], RED);
        }
    }
}

#[test]
fn trims_the_opaque_union_after_color_key_scale_mirror_and_offset() {
    let definition = json!({
        "SPRITE_STATE_DEFAULT":{"uri":"art.png","transparent":"00FF00","sizeMultiplier":"2","cropW":"3","cropX":"1"},
        "SPRITE_STATE_STAND_LEFT":{"flipX":"1","offsX":"1","offsY":"1"},
        "SPRITE_STATE_DESTROY_LEFT":{"frameDelay":"120"}
    });
    let sprite = Sprite::from_bytes(definition.to_string().as_bytes(), |_| {
        Ok(encoded(&[BLUE, Rgba([0, 255, 0, 255]), RED, BLUE, CLEAR], ImageFormat::Png))
    })
    .unwrap();
    // The empty first column on the right-facing pose and the last on the left are trimmed together.
    assert_eq!(sprite.dimensions(), (4, 4));
    let right = sprite.play(State::Stand(Right));
    let left = sprite.play(State::Stand(Left));
    let a = right.sample(ms(0)).unwrap();
    let b = left.sample(ms(0)).unwrap();
    assert_eq!([a.image[(0, 0)], a.image[(1, 1)], a.image[(2, 0)], a.image[(3, 3)]], [RED, RED, BLUE, CLEAR]);
    assert_eq!([b.image[(0, 0)], b.image[(0, 2)], b.image[(2, 2)], b.image[(3, 3)]], [CLEAR, BLUE, RED, RED]);
    let destroy = sprite.play(State::Destroy(Left));
    assert_eq!(destroy.sample(ms(119)).unwrap().remaining, Some(ms(1)));
    assert!(destroy.sample(ms(120)).is_none());
}

#[test]
fn only_whole_pixel_enlargements_can_change_the_native_size() {
    for (multiplier, divider, factor) in [(1, 1, 1), (1, 2, 1), (1, 4, 1), (3, 2, 1), (4, 2, 2), (3, 1, 3)] {
        let definition = json!({
            "SPRITE_STATE_DEFAULT":{"uri":"edge.png","sizeMultiplier":multiplier.to_string(),"sizeDivider":divider.to_string()}
        });
        let sprite =
            Sprite::from_bytes(definition.to_string().as_bytes(), |_| Ok(encoded(&[RED, Rgba([0, 0, 255, 128])], ImageFormat::Png)))
                .unwrap();
        assert_eq!(sprite.dimensions(), (2 * factor, factor));
        let player = sprite.play(State::Default);
        for (x, _, pixel) in player.sample(ms(0)).unwrap().image.enumerate_pixels() {
            assert_eq!(*pixel, if x < factor { RED } else { Rgba([0, 0, 128, 128]) });
        }
    }
}

#[test]
fn animated_gif_delays_win_even_with_an_extra_block_terminator() {
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        for (color, delay) in [(RED, 70), (BLUE, 110)] {
            let image = RgbaImage::from_pixel(2, 1, color);
            encoder.encode_frame(Frame::from_parts(image, 0, 0, Delay::from_numer_denom_ms(delay, 1))).unwrap();
        }
    }
    for padded in [false, true] {
        if padded {
            bytes.insert(bytes.len() - 1, 0);
        }
        let definition = br#"{"SPRITE_STATE_DEFAULT":{"uri":"motion.gif","frameDelay":"750","autoClose":"1"}}"#;
        let sprite = Sprite::from_bytes(definition, |_| Ok(bytes.clone())).unwrap();
        let player = sprite.play(State::Default);
        assert_eq!(player.sample(ms(69)).unwrap().image[(0, 0)], RED);
        assert_eq!(player.sample(ms(70)).unwrap().image[(0, 0)], BLUE);
        assert_eq!(player.sample(ms(179)).unwrap().remaining, Some(ms(1)));
        assert!(player.sample(ms(180)).is_none());
    }
}

#[test]
fn loads_spawn_only_definitions_and_nested_bmp_sheets() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("sheets");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("tile.BMP"), encoded(&[BLUE; 4], ImageFormat::Bmp)).unwrap();
    let definition = temp.path().join("test.spi");
    std::fs::write(&definition, br#"{"SPRITE_STATE_DEFAULT":{"uri":"sheets/tile.BMP"}}"#).unwrap();
    assert_eq!(Sprite::load(definition).unwrap().dimensions(), (4, 1));
}

#[test]
fn definitions_obey_the_same_byte_limit_from_memory_and_disk() {
    let mut bytes = br#"{"SPRITE_STATE_DEFAULT":{"uri":"one.png"}}"#.to_vec();
    bytes.resize(Sprite::MAX_DEFINITION_BYTES, b' ');
    assert!(Sprite::from_bytes(&bytes, |_| Ok(encoded(&[RED], ImageFormat::Png))).is_ok());
    bytes.push(b' ');
    assert!(Sprite::from_bytes(&bytes, |_| panic!("read sheet of oversized pack")).is_err());
    assert!(Sprite::embedded("large.spr", &bytes, |_| panic!("read sheet of oversized pack")).is_err());
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("large.spr");
    std::fs::write(folder.path().join("one.png"), encoded(&[RED], ImageFormat::Png)).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    assert!(Sprite::load(&path).is_err());
}

#[test]
fn incomplete_sheets_do_not_prevent_loading_a_repaired_pack() {
    let definition = br#"{"SPRITE_STATE_DEFAULT":{"uri":"art"}}"#;
    for format in [ImageFormat::Gif, ImageFormat::Png, ImageFormat::Bmp] {
        let sheet = encoded(&[RED, BLUE], format);
        for end in [0, 3, 6, 10, sheet.len() / 2] {
            let result = Sprite::from_bytes(definition, |_| Ok(sheet[..end].to_vec()));
            assert!(result.is_err(), "{format:?} truncated at {end}");
        }
        let sprite = Sprite::from_bytes(definition, |_| Ok(sheet.clone())).unwrap();
        assert_eq!(sprite.dimensions(), (2, 1));
    }
}

#[test]
fn a_broken_chain_cannot_silently_drop_the_later_frames() {
    let mut definition = json!({
        "SPRITE_STATE_DEFAULT": {"uri":"one.png", "isChain":"1"},
        "SPRITE_STATE_DEFAULT_0": {},
        "SPRITE_STATE_DEFAULT_2": {}
    });
    let load = |value: &serde_json::Value| Sprite::from_bytes(value.to_string().as_bytes(), |_| Ok(encoded(&[RED], ImageFormat::Png)));
    assert!(load(&definition).is_err());
    definition["SPRITE_STATE_DEFAULT_1"] = json!({});
    assert!(load(&definition).is_ok());
}

#[test]
fn equivalent_relative_references_read_the_sheet_once() {
    let definition = br#"{
        "SPRITE_STATE_DEFAULT":{"uri":"./art//one.png"},
        "SPRITE_STATE_JUMP_LEFT":{"uri":"art\\.\\one.png"}
    }"#;
    let mut paths = Vec::new();
    Sprite::from_bytes(definition, |uri| {
        paths.push(uri.to_owned());
        Ok(encoded(&[RED], ImageFormat::Png))
    })
    .unwrap();
    assert_eq!(paths, ["art/one.png"]);
}

#[test]
fn invalid_packs_fail_before_playback() {
    for uri in ["../x.png", "folder\\..\\x.png", "/x.png", "D:\\x.png", "https://example.com/x.png", ".", "./", "folder/", "x\0.png"] {
        let definition = json!({"SPRITE_STATE_DEFAULT":{"uri":uri}});
        assert!(Sprite::from_bytes(definition.to_string().as_bytes(), |_| panic!("unsafe sheet lookup")).is_err());
    }
    for bad in [
        json!({"isChain":"1"}),
        json!({"sizeDivider":"0"}),
        json!({"walkMultiplier":"-1"}),
        json!({"walkMultiplier":"NaN"}),
        json!({"walkMultiplier":"inf"}),
        json!({"sizeMultiplier":"4294967295"}),
        json!({"cropX":"99"}),
        json!({"offsY":"9999999"}),
        json!({"flipX":true}),
        json!({"usePrevious":"1"}),
    ] {
        let mut definition = json!({"SPRITE_STATE_DEFAULT":bad});
        definition["SPRITE_STATE_DEFAULT"]["uri"] = json!("test.png");
        assert!(Sprite::from_bytes(definition.to_string().as_bytes(), |_| Ok(encoded(&[RED], ImageFormat::Png))).is_err());
    }
    let empty = br#"{"SPRITE_STATE_DEFAULT":{"uri":"empty.png"}}"#;
    assert!(Sprite::from_bytes(empty, |_| Ok(encoded(&[CLEAR], ImageFormat::Png))).is_err());
    assert!("jump-sideways".parse::<State>().is_err());
    assert_eq!("walk-left".parse::<State>().unwrap(), State::Walk(Left));
}
