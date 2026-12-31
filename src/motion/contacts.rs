//! Sweep in relative coordinates, first over frame bounds, then over occupied runs.
//! A throw can cross a one-pixel item between two ticks.

use super::scene::{Member, Scene};
use super::{BOUNCE_THRESHOLD, Character, Desktop, Duration, Point};
use crate::terrain::Rect;

// One bit per earlier actor in contact order. Distant columns can share a
// slot because collide still checks the exact swept ranges before contact.
const COLUMN_COUNT: usize = 64;
const BLOCK_SIZE: usize = u128::BITS as usize;
struct Columns([u128; COLUMN_COUNT]);

impl Columns {
    fn slots(member: &Member) -> impl Iterator<Item = usize> {
        let first = (member.swept_x.start / 64.0).floor() as i64;
        let last = (member.swept_x.end / 64.0).floor() as i64;
        (first..=last).take(COLUMN_COUNT).map(|x| x as usize % COLUMN_COUNT)
    }

    fn insert(&mut self, member: &Member, index: usize) {
        for slot in Self::slots(member) {
            self.0[slot] |= 1 << index;
        }
    }

    fn candidates(&self, member: &Member) -> u128 {
        Self::slots(member).fold(0, |bits, slot| bits | self.0[slot])
    }
}

pub(super) fn resolve(members: &mut [Member], order: &[usize], desktop: &Desktop, time: Duration) {
    // Small scenes need no index. Temporary effects can exceed the cast limit.
    if order.len() < 16 || order.len() > Scene::MAX_CHARACTERS {
        for (index, &i) in order.iter().enumerate() {
            for &j in &order[..index] {
                let [a, b] = members.get_disjoint_mut([j, i]).unwrap();
                a.collide(b, desktop, time);
            }
        }
        return;
    }
    // Each block tracks 128 consecutive actors. Visit the blocks and their
    // set bits in contact order so a shove still affects every later pair.
    let mut blocks = [const { Columns([0; COLUMN_COUNT]) }; Scene::MAX_CHARACTERS.div_ceil(BLOCK_SIZE)];
    for (index, &i) in order.iter().enumerate() {
        let block = index / BLOCK_SIZE;
        for (n, columns) in blocks[..=block].iter_mut().enumerate() {
            let mut bits = columns.candidates(&members[i]);
            while bits != 0 {
                let slot = bits.trailing_zeros();
                bits &= bits - 1;
                let j = order[n * BLOCK_SIZE + slot as usize];
                let [a, b] = members.get_disjoint_mut([j, i]).unwrap();
                if a.collide(b, desktop, time) {
                    // A shove or change of pose can reach another column.
                    columns.insert(a, slot as usize);
                    bits = columns.candidates(b) & u128::MAX.checked_shl(slot + 1).unwrap_or(0);
                }
            }
        }
        blocks[block].insert(&members[i], index % BLOCK_SIZE);
    }
}

struct Contact {
    vertical: bool,
    reverse: bool,
    // Distance between the two canvas origins at contact.
    separation: f64,
}

struct Sweep {
    start: Point,
    travel: Point,
}

// Times in [0,1] run from the previous tick to the current one.
fn interval(start: f64, travel: f64, low: f64, high: f64) -> Option<(f64, f64)> {
    if (start <= low && start + travel <= low) || (start >= high && start + travel >= high) {
        return None;
    }
    if travel == 0.0 {
        return Some((f64::NEG_INFINITY, f64::INFINITY));
    }
    let a = (low - start) / travel;
    let b = (high - start) / travel;
    Some((a.min(b), a.max(b)))
}

impl Sweep {
    fn hit(&self, a: Rect, b: Rect) -> Option<(f64, bool)> {
        let (left, right) = interval(self.start.x, self.travel.x, b.left - a.right, b.right - a.left)?;
        let (top, bottom) = interval(self.start.y, self.travel.y, b.top - a.bottom, b.bottom - a.top)?;
        let enter = left.max(top);
        let leave = right.min(bottom);
        (leave > 0.0 && enter < leave && enter < 1.0).then_some((enter, top > left))
    }
}

impl Member {
    pub(super) fn collide(&mut self, other: &mut Self, desktop: &Desktop, time: Duration) -> bool {
        if self.swept_x.end <= other.swept_x.start
            || other.swept_x.end <= self.swept_x.start
            || !self.body.tangible()
            || !other.body.tangible()
        {
            return false;
        }
        let Some(hit) = self.contact(other) else {
            return false;
        };
        let first = self.body.player.sprite.behavior;
        let second = other.body.player.sprite.behavior;
        if first.collector && second.item {
            other.body.destroy(time);
        } else if second.collector && first.item {
            self.body.destroy(time);
        } else {
            hit.resolve(self, other, desktop, time);
        }
        true
    }

    // The outermost shared surface along a given axis. A tail beside a foot
    // cannot support it unless they occupy at least one common column.
    fn distance(&self, other: &Self, vertical: bool) -> Option<f64> {
        let dx = self.body.position.x - other.body.position.x;
        let dy = self.body.position.y - other.body.position.y;
        let bounds = other.shape.bounds?;
        // A rising outline can pass the bottom row of a resting foot in one
        // frame. Check the passenger as a whole, still ignoring shelves above it.
        let resting_top = (self.was_on == Some(other.id)).then_some(self.shape.bounds?.top);
        let mut distance = f64::NEG_INFINITY;
        // Runs are traced from top to bottom. Start at the feet and skip any
        // strip that cannot extend the current contact surface.
        for a in self.shape.parts.iter().rev() {
            let reaches = |b: Rect| {
                if vertical {
                    a.left + dx < b.right && a.right + dx > b.left && resting_top.unwrap_or(a.top) + dy < b.bottom
                } else {
                    a.top + dy < b.bottom && a.bottom + dy > b.top
                }
            };
            let separation = |b: Rect| if vertical { a.bottom - b.top } else { a.right - b.left };
            let limit = separation(bounds);
            if limit <= distance || !reaches(bounds) {
                continue;
            }
            for &b in &other.shape.parts {
                if reaches(b) {
                    distance = distance.max(separation(b));
                    if distance == limit {
                        break;
                    }
                }
            }
        }
        distance.is_finite().then_some(distance)
    }

    fn resting(&self, base: &Self, reverse: bool) -> Option<Contact> {
        let mut separation = self.distance(base, true)?;
        let previous = base.before.y - self.before.y;
        // Keep the settled height through the one-pixel bob of an idle pose.
        // Walking off a silhouette or losing a whole surface still releases it.
        let stationary = |m: &Self| m.before.x == m.body.position.x && m.before.y == m.body.position.y;
        let idle = stationary(self) && stationary(base);
        let pixel = f64::from(self.shape.pixel_size.max(base.shape.pixel_size));
        let gap = previous - separation;
        if idle && (0.0..=pixel).contains(&gap) {
            separation = previous;
        }
        // Follow a shifting idle pose without toggling into the jump animation.
        let follow = idle && gap <= 4.0 * pixel;
        (follow || self.body.position.y + separation >= base.body.position.y).then_some(Contact { vertical: true, reverse, separation })
    }

    fn overlap(&self, other: &Self) -> Option<Contact> {
        let dx = self.body.center().x - other.body.center().x;
        let dy = self.body.center().y - other.body.center().y;
        let (left, right) = if dx > 0.0 { (other, self) } else { (self, other) };
        let (top, bottom) = if dy > 0.0 { (other, self) } else { (self, other) };
        let width = left.distance(right, false)?;
        let height = top.distance(bottom, true)?;
        let horizontal = left.body.position.x + width - right.body.position.x;
        let vertical = top.body.position.y + height - bottom.body.position.y;
        // Releases on a shared floor separate sideways.
        if vertical < horizontal && dy.abs() > 0.5 {
            Some(Contact { vertical: true, reverse: dy > 0.0, separation: height })
        } else {
            Some(Contact { vertical: false, reverse: dx > 0.0, separation: width })
        }
    }

    fn contact(&self, other: &Self) -> Option<Contact> {
        let a = self.shape.bounds?;
        let b = other.shape.bounds?;
        if self.was_on == Some(other.id) {
            return self.resting(other, false);
        }
        if other.was_on == Some(self.id) {
            return other.resting(self, true);
        }
        let start = Point { x: self.before.x - other.before.x, y: self.before.y - other.before.y };
        let travel = Point {
            x: (self.body.position.x - self.before.x) - (other.body.position.x - other.before.x),
            y: (self.body.position.y - self.before.y) - (other.body.position.y - other.before.y),
        };
        let sweep = Sweep { start, travel };
        sweep.hit(a, b)?;
        let mut earliest = 1.0;
        let mut contact = None;
        for &first in &self.shape.parts {
            if sweep.hit(first, b).is_none() {
                continue;
            }
            for &second in &other.shape.parts {
                let Some((time, vertical)) = sweep.hit(first, second) else { continue };
                if time < 0.0 {
                    return self.overlap(other);
                }
                if time < earliest {
                    earliest = time;
                    let reverse = if vertical { travel.y < 0.0 } else { travel.x < 0.0 };
                    let (near, far) = if reverse { (second, first) } else { (first, second) };
                    let separation = if vertical { near.bottom - far.top } else { near.right - far.left };
                    contact = Some(Contact { vertical, reverse, separation });
                }
            }
        }
        contact
    }
}

impl Character {
    pub(super) fn tangible(&self) -> bool {
        let pack = self.player.sprite.behavior;
        self.physics() && !self.held() && !pack.ignore_sprites
    }

    fn shift(&mut self, dx: f64, desktop: &Desktop) -> f64 {
        let start = self.position;
        let end = desktop.travel_limits(start, self.size).clamp(Point { x: start.x + dx, y: start.y });
        self.position = desktop.sweep(start, end, self.size, self.player.sprite.behavior.ignore_windows, self.pass_sides());
        self.position.x - start.x
    }

    fn turn(&mut self, sign: f64) {
        if let Some(roam) = &mut self.roam {
            roam.pace.x = sign * roam.pace.x.abs();
        }
    }
}

impl Contact {
    fn resolve(self, a: &mut Member, b: &mut Member, desktop: &Desktop, time: Duration) {
        let (near, far) = if self.reverse { (b, a) } else { (a, b) };
        if self.vertical {
            let y = far.body.position.y - self.separation;
            let limits = desktop.travel_limits(near.body.position, near.body.size);
            if (limits.top..=limits.bottom).contains(&y) {
                near.land_on(far, y, limits, desktop, time);
                return;
            }
            // No room to stack at the desktop boundary. Separate horizontally.
            let (left, right) = if near.body.center().x <= far.body.center().x { (near, far) } else { (far, near) };
            if let Some(width) = left.distance(right, false) {
                left.bump(right, width, desktop, time);
            }
        } else {
            near.bump(far, self.separation, desktop, time);
        }
    }
}

impl Member {
    fn land_on(&mut self, base: &Self, y: f64, limits: Rect, desktop: &Desktop, time: Duration) {
        // A broader jump frame can overlap the old perch at takeoff. Use the
        // actual sweep here, since a floor impact may already have reversed velocity.
        if self.body.position.y - self.before.y < base.body.position.y - base.before.y {
            return;
        }
        let falling = self.body.velocity.y;
        let speed = falling - base.body.velocity.y;
        self.body.position.y = y;
        self.body.velocity.y = base.body.velocity.y.min(0.0);
        if speed > BOUNCE_THRESHOLD {
            // A jumper can toss a passenger. Don't amplify the same impulse again
            // at every level of a falling or rising stack.
            if self.was_on == Some(base.id) && base.was_on.is_none() {
                self.body.velocity.y = (self.body.velocity.y * 1.24).max(-super::MAX_SPEED);
            }
            self.body.velocity.y = self.body.velocity.y.min(-falling * 0.24);
            self.body.support = None;
        } else {
            self.body.support = Some(base.id);
            self.body.slow_on_ground(desktop);
        }
        self.body.update_pose(desktop, self.body.support.is_some(), time);
        // A landing can put the feet somewhere different from the jump pose.
        let before = self.shape.clone();
        self.sample_shape(time);
        if self.body.support.is_some() && !std::sync::Arc::ptr_eq(&before, &self.shape) {
            if let Some(height) = self.distance(base, true) {
                self.body.position.y = (base.body.position.y - height).clamp(limits.top, limits.bottom);
            } else {
                self.body.support = None;
                self.body.next_step = Some(time + super::STEP);
            }
        }
    }

    fn bump(&mut self, other: &mut Self, width: f64, desktop: &Desktop, time: Duration) {
        let (first, second) = (&mut self.body, &mut other.body);
        // Share separation and impulse by area. Transfer any correction blocked by a wall.
        let mass_a = first.size.x * first.size.y;
        let mass_b = second.size.x * second.size.y;
        let share = mass_b / (mass_a + mass_b);
        let overlap = first.position.x + width - second.position.x;
        if overlap <= 0.0 {
            return;
        }
        let moved = -first.shift(-overlap * share, desktop);
        let rest = overlap - moved;
        let pushed = second.shift(rest, desktop);
        if pushed < rest {
            first.shift(pushed - rest, desktop);
        }
        let impulse = (first.velocity.x - second.velocity.x).max(0.0) * 1.45;
        first.velocity.x -= impulse * share;
        second.velocity.x += impulse * (1.0 - share);
        first.turn(-1.0);
        second.turn(1.0);
        for member in [self, other] {
            let character = &mut member.body;
            character.update_pose(desktop, character.velocity.y == 0.0 && character.supported(desktop), time);
            member.sample_shape(time);
        }
    }
}
