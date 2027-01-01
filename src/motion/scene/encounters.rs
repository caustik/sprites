//! Reactions use the same clock, movement and contact rules as ordinary roaming.

use super::{Character, Controls, Duration, Gravity, Id, Point, Scene, State};
use crate::Facing;
use crate::roam::{Hop, Personality};

impl Character {
    fn companion(&self) -> bool {
        self.tangible() && !self.player.clip.once && !self.player.sprite.behavior.item
    }

    // A rider can still have focus after a drop. Steering cancels the spring.
    fn can_ride(&self) -> bool {
        self.companion() && self.controls.is_none_or(|keys| keys == Controls::default())
    }

    fn can_react(&self) -> bool {
        self.controls.is_none() && self.companion()
    }

    fn resting(&self, time: Duration) -> bool {
        self.next_step.is_none()
            && self.can_react()
            && !self.player.sprite.behavior.fly
            && self.roam.as_ref().is_some_and(|r| time >= r.encounter_after && r.pace.x == 0.0)
    }

    fn look(&mut self, x: f64, time: Duration) {
        let linger = self.player.sprite.behavior.personality == Personality::Sleepy;
        let side = if x < self.center().x { Facing::Left } else { Facing::Right };
        self.select(State::Stand(side), time);
        self.roam.as_mut().unwrap().watch(time, linger);
    }
}

impl Scene {
    // Look for company only at the end of a rest. A sleeping cast needs no new timer.
    pub(super) fn update_encounters(&mut self) {
        if !self.auto_move() || self.gravity() != Gravity::On {
            return;
        }
        for i in 0..self.members.len() {
            let body = &self.members[i].body;
            let Some(roam) = &body.roam else { continue };
            if !body.can_react() || body.player.sprite.behavior.fly {
                continue;
            }
            if let Some(hop) = roam.hop {
                if self.tick >= roam.next {
                    self.take_off(i, hop);
                }
                continue;
            }
            if self.tick < roam.encounter_after {
                continue;
            }
            let direction = roam.pace.x.signum();
            if roam.pace.x * body.velocity.x > 0.0 && self.at_ledge(body, direction) {
                let roam = self.members[i].body.roam.as_mut().unwrap();
                roam.prepare_hop(self.tick, Hop::Ledge(direction));
            } else if self.members.len() > 1 && self.tick >= roam.next && body.resting(self.tick) {
                self.meet(i);
            }
        }
    }

    // Brake with the centre near the end of an exposed window top. A display
    // boundary, a passenger's perch or a fast throw is never an invitation to jump.
    fn at_ledge(&self, body: &Character, direction: f64) -> bool {
        let behavior = body.player.sprite.behavior;
        let collider = body.collider();
        if !behavior.jump
            || behavior.ignore_windows
            || body.support.is_some()
            || body.velocity.y != 0.0
            || body.velocity.x.abs() > 150.0
            || self.desktop.on_floor(body.position, collider)
        {
            return false;
        }
        let ahead = Point { x: body.position.x + direction * (collider.bounds.size().x * 0.5 + 6.0), ..body.position };
        self.desktop.supports(body.position, collider) && !self.desktop.supports(ahead, collider)
    }

    pub(super) fn passenger(&mut self, rider: usize, support: Id) {
        if !self.auto_move() || self.gravity() != Gravity::On || !self.members[rider].body.can_ride() {
            return;
        }
        let Some(i) = self.index(support) else { return };
        let id = self.members[rider].id;
        let base = &mut self.members[i].body;
        let behavior = base.player.sprite.behavior;
        if behavior.personality == Personality::Bouncy && behavior.jump && base.resting(self.tick) {
            base.roam.as_mut().unwrap().prepare_hop(self.tick, Hop::Passenger(id));
        }
    }

    fn take_off(&mut self, i: usize, hop: Hop) {
        let member = &self.members[i];
        let body = &member.body;
        // The passenger may have stepped off or the ledge may have moved during the pause.
        let velocity = match hop {
            Hop::Passenger(id) if self.get(id).is_some_and(|r| r.support == Some(member.id) && r.can_ride()) => {
                Some(Point { x: 0.0, y: -680.0 })
            }
            Hop::Ledge(direction) if self.at_ledge(body, direction) => Some(Point { x: direction * 156.0, y: -530.0 }),
            _ => None,
        };
        let body = &mut self.members[i].body;
        body.roam.as_mut().unwrap().pause(self.tick);
        if let Some(velocity) = velocity
            && body.velocity == Point::default()
            && body.supported(&self.desktop)
        {
            body.launch(velocity, &self.desktop, self.tick);
        }
    }

    fn meet(&mut self, i: usize) {
        let body = &self.members[i].body;
        let origin = body.center();
        let feet = body.position.y + body.collider().bounds.bottom;
        let curious = body.player.sprite.behavior.personality == Personality::Curious;
        let mut friend = None;
        let mut flyer = None;
        for (j, other) in self.members.iter().enumerate() {
            if i == j {
                continue;
            }
            let other = &other.body;
            let offset = other.center().x - origin.x;
            let distance = offset.abs();
            if distance > 180.0 {
                continue;
            }
            if curious
                && other.player.sprite.behavior.fly
                && other.roaming()
                && other.can_react()
                && (40.0..=128.0).contains(&(origin.y - other.center().y))
                && distance >= 56.0
                && flyer.is_none_or(|(_, nearest)| distance < nearest)
            {
                flyer = Some((offset, distance));
            }
            // Transparent margins can overlap slightly while their feet share a ledge.
            let gap = distance - (body.size.x + other.size.x) * 0.5;
            if (-4.0..=54.0).contains(&gap)
                && (feet - (other.position.y + other.collider().bounds.bottom)).abs() < 5.0
                && other.resting(self.tick)
                && friend.is_none_or(|(_, nearest)| distance < nearest)
            {
                friend = Some((j, distance));
            }
        }
        if let Some((offset, _)) = flyer {
            let body = &mut self.members[i].body;
            body.roam.as_mut().unwrap().chase(self.tick, offset);
            body.next_step = Some(self.tick);
        } else if let Some((j, _)) = friend {
            let [a, b] = self.members.get_disjoint_mut([i, j]).unwrap();
            a.body.look(b.body.center().x, self.tick);
            b.body.look(origin.x, self.tick);
        }
    }

    // Both the live client and the single-clock network call this only after admission.
    pub(super) fn welcome(&mut self, visitor: usize) {
        self.start_trail(visitor);
        let guest = &mut self.members[visitor].body;
        // The single-clock network moves the actor itself. Handles belong to its old scene.
        if let Some(roam) = &mut guest.roam {
            roam.hop = None;
        }
        let at = guest.center();
        if !guest.tangible() || !self.auto_move() || self.gravity() != Gravity::On {
            return;
        }
        let distance = |body: &Character| {
            let center = body.center();
            (at.x - center.x).hypot(at.y - center.y)
        };
        let nearest = self
            .members
            .iter_mut()
            .enumerate()
            .filter(|(i, m)| *i != visitor && m.body.resting(self.tick))
            .map(|(_, m)| (distance(&m.body), m))
            .filter(|(d, _)| *d <= 200.0)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, member)) = nearest {
            member.body.look(at.x, self.tick);
        }
    }
}
