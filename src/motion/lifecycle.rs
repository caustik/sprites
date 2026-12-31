//! Final animations and non-destructive opacity changes on shared artwork.

use super::{Character, Desktop, Duration, Point, Sample, State};

const FADE: Duration = Duration::from_millis(320);

pub(super) struct Exit {
    end: Duration,
    fade: Duration,
}

impl Exit {
    pub(super) fn apply(&self, now: Duration, sample: &mut Sample) {
        let remaining = self.end.saturating_sub(now);
        let mut wake = remaining;
        if !self.fade.is_zero() {
            if remaining > self.fade {
                wake = remaining - self.fade;
            } else {
                sample.opacity = (remaining.as_nanos() * 255 / self.fade.as_nanos()) as u8;
                wake = wake.min(Duration::from_millis(16));
            }
        }
        sample.remaining = Some(sample.remaining.map_or(wake, |t| t.min(wake)));
    }
}

impl Character {
    /// Whether this character is playing its final frames.
    pub fn exiting(&self) -> bool {
        self.exit.is_some()
    }

    pub(super) fn destroy(&mut self, now: Duration) {
        if self.exiting() {
            return;
        }
        self.grab = None;
        self.next_step = None;
        self.support = None;
        self.roam = None;
        self.velocity = Point::default();
        let fade = self.player.sprite.behavior.fade;
        let pose = State::Destroy(self.facing());
        let duration = if self.player.sprite.clips.contains_key(&pose) {
            self.select(pose, now);
            self.player.started = now;
            self.player.phase = Duration::ZERO;
            self.player.clip.duration()
        } else if fade {
            FADE
        } else {
            Duration::ZERO
        };
        self.exit = Some(Exit { end: now + duration, fade: if fade { duration.min(FADE) } else { Duration::ZERO } });
    }

    pub(super) fn end(&self) -> Option<Duration> {
        if let Some(exit) = &self.exit {
            return Some(exit.end);
        }
        self.player.clip.once.then(|| self.player.started + self.player.clip.duration().saturating_sub(self.player.phase))
    }

    pub(super) fn center(&self) -> Point {
        Point { x: self.position.x + self.size.x / 2.0, y: self.position.y + self.size.y / 2.0 }
    }

    pub(super) fn react(&mut self, center: Point, radius: f64, desktop: &Desktop, now: Duration) {
        let behavior = self.player.sprite.behavior;
        if self.held() || !self.physics() {
            return;
        }
        let target = self.center();
        let offset = Point { x: target.x - center.x, y: target.y - center.y };
        let distance = offset.x.hypot(offset.y);
        if distance >= radius {
            return;
        }
        if behavior.mortal {
            self.destroy(now);
        } else {
            let strength = 1.0 - distance / radius;
            self.launch(Point { x: offset.x / distance.max(1.0) * strength * 750.0, y: -strength * 700.0 }, desktop, now);
        }
    }
}
