//! Native pixel drawing shared by both showcase renderers.

use image::{Rgba, RgbaImage};
use sprites::Scene;

pub(super) const FLOOR: i32 = 232;
pub(super) const INK: u32 = 0x191930;
pub(super) const MINT: u32 = 0x81f2dc;
pub(super) const GOLD: u32 = 0xffdf86;

pub(super) struct Canvas(pub RgbaImage);

impl Canvas {
    pub(super) fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let [_, r, g, b] = color.to_be_bytes();
        for i in y.max(0)..(y + h).min(self.0.height() as i32) {
            for j in x.max(0)..(x + w).min(self.0.width() as i32) {
                self.0.put_pixel(j as u32, i as u32, Rgba([r, g, b, 255]));
            }
        }
    }

    pub(super) fn disc(&mut self, x: i32, y: i32, r: i32, color: u32) {
        for dy in -r..=r {
            let dx = ((r * r - dy * dy) as f64).sqrt() as i32;
            self.rect(x - dx, y + dy, dx * 2 + 1, 1, color);
        }
    }

    pub(super) fn pointer(&mut self, x: i32, y: i32, highlight: bool) {
        if highlight {
            self.disc(x, y, 5, INK);
            self.disc(x, y, 4, MINT);
        }
        for row in 0..14 {
            self.rect(x + 1, y + 1 + row, 1 + row.min(11), 1, INK);
        }
        for row in 0..10 {
            self.rect(x + 3, y + 4 + row, 1 + row.min(7), 1, 0xfff6eb);
        }
        for row in 0..7 {
            self.rect(x + 5 + row / 2, y + 12 + row, 6, 1, INK);
            self.rect(x + 6 + row / 2, y + 11 + row, 3, 1, 0xfff6eb);
        }
    }

    pub(super) fn draw(&mut self, scene: &Scene) {
        for (_, (x, y), sample) in scene.frames() {
            for (i, j, pixel) in sample.image.enumerate_pixels() {
                if pixel[3] == 0 {
                    continue;
                }
                let (px, py) = (x + i as i32, y + j as i32);
                if py >= FLOOR || px < 0 || py < 0 || px as u32 >= self.0.width() || py as u32 >= self.0.height() {
                    continue;
                }
                let bg = self.0.get_pixel_mut(px as u32, py as u32);
                let fade = u32::from(sample.opacity);
                let alpha = u32::from(pixel[3]) * fade / 255;
                for channel in 0..3 {
                    bg[channel] = ((u32::from(pixel[channel]) * fade + u32::from(bg[channel]) * (255 - alpha) + 127) / 255) as u8;
                }
            }
        }
    }
}
