//! One-way crossings carry only the state needed to enter another scene.

use super::{Character, Duration, Id, Point, Scene, Sprite, State, network};
use crate::terrain::Passage;
use crate::{Original, Source};
use serde::{Deserialize, Serialize};

/// The complete transferable state. Neither a pack path nor a target address is accepted.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flight {
    original: Original,
    passage: Passage,
    travel: [f64; 2],
    velocity: [f64; 2],
    pose: State,
    phase_ms: u32,
    roaming: bool,
}

impl Flight {
    /// Which bundled character to use on the receiving desktop.
    pub fn original(&self) -> Original {
        self.original
    }

    /// Reject malformed motion before forwarding it or applying it to a scene.
    fn valid(&self) -> bool {
        self.passage.valid()
            && self.travel.iter().all(|v| v.abs() <= 64.0)
            && self.velocity.iter().all(|v| v.abs() <= super::super::MAX_SPEED)
            && !matches!(self.pose, State::Destroy(_) | State::Default)
            && self.phase_ms < 60_000
    }

    /// Number of places forward in the ring, including zero for a local wrap.
    pub fn offset(&self, count: usize) -> Option<usize> {
        (count > 0 && self.valid()).then(|| network::destination(0, count, self.passage.direction))
    }
}

impl Scene {
    /// Advance a connected desktop and count the flights queued for delivery.
    /// Local packs and flights that cannot enter the send queue wrap at home.
    pub fn send_flights(&mut self, now: Duration, mut send: impl FnMut(Flight) -> bool) -> usize {
        let mut sent = 0;
        let mut pending = Vec::new();
        self.advance_with(now, |scene| {
            scene.step(|member, offset| {
                let Some(Source::Original(original)) = member.body.player.sprite.source else { return false };
                pending.push((member.id, original, offset));
                true
            });
            for (id, original, offset) in pending.drain(..) {
                let i = scene.index(id).unwrap();
                let member = &scene.members[i];
                let body = &member.body;
                let player = &body.player;
                let phase = player.elapsed(scene.tick).as_millis() % player.clip.duration().as_millis().max(1);
                let flight = Flight {
                    original,
                    passage: scene.desktop.passage(member.before, body.size, offset),
                    travel: [body.position.x - member.before.x, body.position.y - member.before.y],
                    velocity: [body.velocity.x, body.velocity.y],
                    pose: body.pose,
                    phase_ms: phase as u32,
                    roaming: body.roaming(),
                };
                if flight.valid() && send(flight) {
                    scene.members.remove(i);
                    sent += 1;
                    scene.dirty = true;
                } else {
                    scene.enter(i, offset);
                }
            }
        });
        sent
    }

    /// Admit a visitor using the receiving desktop's current edges and cast limit.
    pub fn arrive(&mut self, flight: Flight, sprite: &Sprite) -> Option<Id> {
        if !self.can_add(1) || !flight.valid() || sprite.source() != Some(&Source::Original(flight.original)) {
            return None;
        }
        let (w, h) = sprite.dimensions();
        let size = Point { x: w.into(), y: h.into() };
        if !flight.passage.crosses(size, flight.travel) {
            return None;
        }
        let at = self.desktop.arrival(flight.passage, size)?;
        let mut body = Character::at(sprite, &self.desktop, (0, 0), Some(flight.pose), self.tick);
        body.placement = super::Placement::Live;
        body.player.phase = Duration::from_millis(flight.phase_ms.into());
        body.velocity = Point { x: flight.velocity[0], y: flight.velocity[1] };
        body.position = at;
        let id = self.insert(body, flight.roaming.then(|| fastrand::u64(..)), self.tick);
        let i = self.members.len() - 1;
        self.members[i].body.position = Point { x: at.x + flight.travel[0], y: at.y + flight.travel[1] };
        self.enter(i, Point::default());
        self.finish(self.tick);
        Some(id)
    }
}
