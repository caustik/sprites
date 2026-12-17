//! Render a deterministic throw without a desktop, system clock, or real pointer.

use std::fs::File;
use std::time::Duration;

use anyhow::{Context, Result};
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, Rgba, RgbaImage, imageops};
use sprites::{Character, Desktop, Sprite};

fn main() -> Result<()> {
    let output = std::env::args_os().nth(1).context("pass an output GIF path")?;
    let mut gif = GifEncoder::new_with_speed(File::create_new(output)?, 10);
    gif.set_repeat(Repeat::Infinite)?;

    let sprite = Sprite::load("examples/pip.spr")?;
    let desktop = Desktop::new([[0, 0, 432, 162]])?;
    let mut pip = Character::new(&sprite, &desktop, (48, 12), None);
    let background = RgbaImage::from_fn(432, 176, |x, y| {
        Rgba(match y {
            162..=163 => [95, 155, 148, 255],
            164.. => [35, 66, 75, 255],
            _ if x % 24 == 0 && y % 24 == 0 => [66, 70, 96, 255],
            _ => [35, 34, 56, 255],
        })
    });

    for tick in 0..122 {
        let now = Duration::from_millis(tick * 20);
        // Lift by the scarf, then sweep up and to the right.
        let pointer = match tick {
            32..=44 => Some((66 - (tick as i32 - 32) * 2, 145 - (tick as i32 - 32) * 3)),
            45..=49 => Some((42 + (tick as i32 - 44) * 9, 109 - (tick as i32 - 44) * 5)),
            _ => None,
        };
        if let Some(point) = pointer {
            match tick {
                32 => pip.press(point, now),
                49 => pip.release(point, &desktop, now),
                _ => pip.drag(point, &desktop, now),
            }
        }
        let sample = pip.sample(&desktop, now).unwrap();
        let (x, y) = pip.position();
        let mut canvas = background.clone();
        // Pip's artwork has binary alpha.
        imageops::overlay(&mut canvas, sample.image.as_ref(), x.into(), y.into());
        if let Some((x, y)) = pointer {
            for dy in -4..=4 {
                for dx in -4..=4 {
                    if (9..=18).contains(&(dx * dx + dy * dy)) {
                        canvas.put_pixel((x + dx) as u32, (y + dy) as u32, Rgba([240, 254, 252, 255]));
                    }
                }
            }
        }
        gif.encode_frame(Frame::from_parts(canvas, 0, 0, Delay::from_numer_denom_ms(20, 1)))?;
    }
    Ok(())
}
