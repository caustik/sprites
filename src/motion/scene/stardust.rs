//! Short-lived, local artwork sampled along a visitor's actual path.

use super::{Character, Desktop, Duration, Id, Point, STEP, Scene};
use crate::terrain::Rect;
use image::{Rgba, RgbaImage};

const EMIT: Duration = Duration::from_millis(432);
const FADE: Duration = Duration::from_millis(400);
const SAMPLES: usize = (EMIT.as_millis() / STEP.as_millis()) as usize + 1;
const LENGTH: f64 = 216.0;
const MARGIN: f64 = 36.0;

#[derive(Clone, Copy)]
struct Spark {
    born: Duration,
    at: Point,
    distance: f64,
}

pub(super) struct Stardust {
    screen: Rect,
    // One sample at most per physics step, in a single allocation per arrival.
    sparks: [Spark; SAMPLES],
    last: usize,
}

impl Stardust {
    pub(super) fn new(desktop: &Desktop, guest: &Character, now: Duration) -> Self {
        let screen = desktop.span(guest.position, guest.collider());
        let first = Spark { born: now, at: Self::anchor(screen, guest.center()), distance: 0.0 };
        Self { screen, sparks: [first; SAMPLES], last: 0 }
    }

    // A slow walker's centre can stay offscreen for the whole effect.
    fn anchor(screen: Rect, center: Point) -> Point {
        let inset = |v: f64, low: f64, high: f64| {
            let margin = 12.0_f64.min((high - low) / 2.0);
            v.clamp(low + margin, high - margin)
        };
        Point { x: inset(center.x, screen.left, screen.right), y: inset(center.y, screen.top, screen.bottom) }
    }

    pub(super) fn follow(&mut self, guest: &Character, now: Duration) {
        if self.last + 1 == SAMPLES || now - self.sparks[0].born > EMIT || guest.held() || !guest.physics() {
            return;
        }
        let at = Self::anchor(self.screen, guest.center());
        let previous = self.sparks[self.last];
        // Fast throws shed sparks by distance, slow arrivals by time. Skip abrupt jumps.
        let gap = (at.x - previous.at.x).hypot(at.y - previous.at.y);
        if gap > 36.0 || (gap < 14.0 && now - previous.born < Duration::from_millis(56)) {
            return;
        }
        self.last += 1;
        self.sparks[self.last] = Spark { born: now, at, distance: previous.distance + gap };
    }

    pub(super) fn finished(&self, now: Duration) -> bool {
        now >= self.sparks[self.last].born + FADE
    }

    fn draw(&self, now: Duration) -> ((i32, i32), RgbaImage) {
        let sparks = &self.sparks[..=self.last];
        let head = self.sparks[self.last];
        let first = sparks.partition_point(|s| head.distance - s.distance >= LENGTH || s.born + FADE <= now);
        let tail = sparks[first];

        // Centre the layer between the oldest and newest visible sparks. Even
        // around a bend, the whole path fits inside its length plus drift.
        let axis = |a: f64, b: f64, low: f64, high: f64| {
            let size = (LENGTH + MARGIN * 2.0).min(high - low);
            let origin = ((a + b - size) / 2.0).round().clamp(low, high - size);
            (origin as i32, size as u32)
        };
        let Rect { left, top, right, bottom } = self.screen;
        let (x, width) = axis(head.at.x, tail.at.x, left, right);
        let (y, height) = axis(head.at.y, tail.at.y, top, bottom);
        let mut image = RgbaImage::new(width, height);
        for (i, spark) in sparks.iter().enumerate().skip(first) {
            let age = (now - spark.born).div_duration_f64(FADE);
            let t = age.max((head.distance - spark.distance) / LENGTH);
            let fade = ((1.0 - t) * 2.0).min(1.0);
            let glint = 1.0 - (t - 0.33).abs();
            for j in 0..2 {
                let n = 2 * i + j;
                let dx = ((n * 7 + 4) % 17) as f64 - 8.0;
                let dy = ((n * 13 + 9) % 23) as f64 - 11.0;
                let cx = (spark.at.x + dx * (0.9 + t)).round() as i32 - x;
                let cy = (spark.at.y + dy * (1.0 + t) - 6.0 * t).round() as i32 - y;
                let size = if n.is_multiple_of(3) {
                    6.0
                } else if j == 0 {
                    3.0
                } else {
                    1.5
                };
                let radius = (size * glint).round() as i32;
                Self::twinkle(&mut image, (cx, cy), radius, j == 0, fade);
            }
        }
        ((x, y), image)
    }

    // Dark tips stand out over white windows, bright cores over dark ones.
    fn twinkle(image: &mut RgbaImage, (x, y): (i32, i32), radius: i32, gold: bool, fade: f64) {
        let (light, rim) = if gold { ([255, 196, 44, 255], [198, 78, 32, 255]) } else { ([76, 245, 227, 255], [24, 113, 169, 255]) };
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let arm = dx.abs().max(dy.abs());
                let side = dx.abs().min(dy.abs());
                let color = match side {
                    0 if arm <= radius / 2 => [255, 255, 229, 255],
                    0 if arm < radius => light,
                    1 if arm <= radius - 3 => light,
                    0 => rim,
                    1 if arm < radius => rim,
                    2 if arm <= radius - 3 => rim,
                    _ => continue,
                };
                if let Some(pixel) = image.get_pixel_mut_checked((x + dx) as u32, (y + dy) as u32) {
                    *pixel = Rgba(color.map(|v| (f64::from(v) * fade).round() as u8));
                }
            }
        }
    }
}

impl Scene {
    /// A click-through trail in desktop pixels behind the character's normal frame.
    pub fn stardust(&self, id: Id) -> Option<((i32, i32), RgbaImage)> {
        self.members[self.index(id)?].trail.as_ref().map(|trail| trail.draw(self.now))
    }
}
