//! Each roaming character makes decisions on its own simulation clock.

use std::time::Duration;

use crate::{Behavior, Id, terrain::Point};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Personality {
    Ordinary,
    Curious,
    Sleepy,
    Bouncy,
}

// Only actions with a wind-up need to remember what prompted them.
#[derive(Clone, Copy)]
pub(crate) enum Hop {
    Ledge(f64),
    Passenger(Id),
}

pub(crate) struct Roam {
    random: u64,
    pub next: Duration,
    pub pace: Point,
    pub hop: Option<Hop>,
    pub encounter_after: Duration,
}

impl Roam {
    pub fn new(seed: u64, now: Duration) -> Self {
        let mut walk = Self { random: seed, next: now, pace: Point::default(), hop: None, encounter_after: now };
        walk.pause(now);
        walk
    }

    // The same seed gives the same decisions across platforms and refresh rates.
    fn pick(&mut self, count: u64) -> u64 {
        self.random = self.random.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.random >> 32) % count
    }

    pub fn pause(&mut self, now: Duration) {
        self.rest(now, Personality::Ordinary);
    }

    fn rest(&mut self, now: Duration, personality: Personality) {
        let millis = match personality {
            Personality::Sleepy => 4000 + self.pick(2600),
            Personality::Bouncy => 850 + self.pick(1100),
            _ => 1550 + self.pick(1100),
        };
        self.hop = None;
        self.pace = Point::default();
        self.next = now + Duration::from_millis(millis);
    }

    pub fn watch(&mut self, now: Duration, linger: bool) {
        let millis = if linger { 3900 + self.pick(1800) } else { 650 + self.pick(600) };
        let previous = self.next;
        self.engage(now, millis);
        self.next = self.next.max(previous);
    }

    pub fn prepare_hop(&mut self, now: Duration, hop: Hop) {
        let delay = match hop {
            Hop::Ledge(_) => 520,
            Hop::Passenger(_) => 360,
        };
        self.engage(now, delay);
        self.hop = Some(hop);
    }

    pub fn chase(&mut self, now: Duration, offset: f64) {
        // One short dash toward the sighting. The flyer can escape or change course.
        self.engage(now, (offset.abs() * 6.0) as u64);
        self.pace.x = offset.signum() * 148.0;
    }

    fn engage(&mut self, now: Duration, millis: u64) {
        self.pace = Point::default();
        self.next = now + Duration::from_millis(millis);
        self.encounter_after = now + Duration::from_millis(8000 + self.pick(5000));
    }

    pub fn steer(&mut self, time: Duration, behavior: Behavior, can_steer: bool, velocity: &mut Point, dt: f64, walk_multiplier: f64) {
        if time >= self.next {
            self.decide(time, behavior, can_steer, velocity, walk_multiplier);
        }
        if can_steer {
            let impulse = if behavior.fly { 370.0 * dt } else { 800.0 * dt };
            velocity.x += (self.pace.x * walk_multiplier - velocity.x).clamp(-impulse, impulse);
            if behavior.fly {
                velocity.y += (self.pace.y - velocity.y).clamp(-impulse, impulse);
            }
        }
    }

    fn decide(&mut self, time: Duration, behavior: Behavior, can_steer: bool, velocity: &mut Point, walk_multiplier: f64) {
        if !can_steer || (!behavior.fly && velocity.x.abs() > 180.0 * walk_multiplier.max(1.0)) {
            self.next = time + Duration::from_millis(350);
            return;
        }
        if self.pace.x != 0.0 && self.pick(3) != 0 {
            self.rest(time, behavior.personality);
            return;
        }
        self.next = time + Duration::from_millis(1450 + self.pick(2050));
        let sign = if self.pick(2) == 0 { 1.0 } else { -1.0 };
        self.pace.x = sign * (54 + self.pick(46)) as f64;
        let jump_odds = match behavior.personality {
            Personality::Bouncy => 2,
            Personality::Sleepy => 7,
            _ => 3,
        };
        if behavior.fly {
            self.pace.y = self.pick(101) as f64 - 50.0;
        } else if behavior.jump && self.pick(jump_odds) == 0 {
            velocity.y = -(540.0 + self.pick(200) as f64);
            velocity.x = self.pace.x * walk_multiplier * 1.7;
        }
    }
}
