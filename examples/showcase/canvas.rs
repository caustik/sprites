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

    /// Draw a label using the five-pixel lettering shared by the showcase scenes.
    pub(super) fn text(&mut self, left: i32, top: i32, s: &str, scale: i32, color: u32) {
        for (i, letter) in s.chars().enumerate() {
            let rows = match letter {
                'A' => [14, 17, 17, 31, 17, 17, 17],
                'B' => [30, 17, 17, 30, 17, 17, 30],
                'C' => [14, 17, 16, 16, 16, 17, 14],
                'D' => [30, 17, 17, 17, 17, 17, 30],
                'E' => [31, 16, 16, 30, 16, 16, 31],
                'F' => [31, 16, 16, 30, 16, 16, 16],
                'G' => [14, 17, 16, 23, 17, 17, 14],
                'I' => [31, 4, 4, 4, 4, 4, 31],
                'K' => [17, 18, 20, 24, 20, 18, 17],
                'L' => [16, 16, 16, 16, 16, 16, 31],
                'M' => [17, 27, 21, 21, 17, 17, 17],
                'N' => [17, 25, 25, 21, 19, 19, 17],
                'O' | '0' => [14, 17, 17, 17, 17, 17, 14],
                'P' => [30, 17, 17, 30, 16, 16, 16],
                'R' => [30, 17, 17, 30, 20, 18, 17],
                'S' => [15, 16, 16, 14, 1, 1, 30],
                'T' => [31, 4, 4, 4, 4, 4, 4],
                'U' => [17, 17, 17, 17, 17, 17, 14],
                'V' => [17, 17, 17, 17, 17, 10, 4],
                'W' => [17, 17, 17, 21, 21, 27, 17],
                'Y' => [17, 17, 10, 4, 4, 4, 4],
                '-' => [0, 0, 0, 31, 0, 0, 0],
                '1' => [4, 12, 4, 4, 4, 4, 14],
                '2' => [14, 17, 1, 2, 4, 8, 31],
                '3' => [30, 1, 1, 14, 1, 1, 30],
                '4' => [2, 6, 10, 18, 31, 2, 2],
                '5' => [31, 16, 16, 30, 1, 1, 30],
                '6' => [14, 16, 16, 30, 17, 17, 14],
                '7' => [31, 1, 2, 4, 8, 8, 8],
                '8' => [14, 17, 17, 14, 17, 17, 14],
                '9' => [14, 17, 17, 15, 1, 1, 14],
                _ => [0; 7],
            };
            for (y, row) in rows.into_iter().enumerate() {
                for x in 0..5 {
                    if row & (16 >> x) != 0 {
                        self.rect(left + (6 * i as i32 + x) * scale, top + y as i32 * scale, scale, scale, color);
                    }
                }
            }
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
        for (id, position, sample) in scene.frames() {
            if let Some((origin, trail)) = scene.stardust(id) {
                self.blend(origin, &trail, 255);
            }
            self.blend(position, &sample.image, sample.opacity);
        }
    }

    fn blend(&mut self, (x, y): (i32, i32), image: &RgbaImage, opacity: u8) {
        for (i, j, pixel) in image.enumerate_pixels() {
            if pixel[3] == 0 {
                continue;
            }
            let (px, py) = (x + i as i32, y + j as i32);
            if py >= FLOOR || px < 0 || py < 0 || px as u32 >= self.0.width() || py as u32 >= self.0.height() {
                continue;
            }
            let bg = self.0.get_pixel_mut(px as u32, py as u32);
            let fade = u32::from(opacity);
            let alpha = u32::from(pixel[3]) * fade / 255;
            for channel in 0..3 {
                bg[channel] = ((u32::from(pixel[channel]) * fade + u32::from(bg[channel]) * (255 - alpha) + 127) / 255) as u8;
            }
        }
    }
}
