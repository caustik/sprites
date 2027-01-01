//! One-way crossings carry only the state needed to enter another scene.

use super::{Character, Duration, Id, Point, Scene, Sprite, State, network};
use crate::terrain::Passage;
use crate::{Fingerprint, Original, Source};
use serde::{Deserialize, Serialize};

// Preserve the original three JSON strings. New bundled names can cross a
// relay built before their artwork existed. Only the receiver resolves them.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum Identity {
    Bundled(String),
    Custom(Fingerprint),
}

/// The complete transferable state. Neither a pack path nor a target address is accepted.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flight {
    #[serde(rename = "original")]
    identity: Identity,
    passage: Passage,
    travel: [f64; 2],
    velocity: [f64; 2],
    pose: State,
    phase_ms: u32,
    roaming: bool,
}

impl Flight {
    /// Resolve a bundled name against this build's catalog.
    pub fn original(&self) -> Option<Original> {
        let Identity::Bundled(name) = &self.identity else { return None };
        Original::ALL.iter().copied().find(|original| original.name() == name)
    }

    /// Match a custom character without sharing its files or local name.
    pub fn fingerprint(&self) -> Option<Fingerprint> {
        match self.identity {
            Identity::Custom(hash) => Some(hash),
            Identity::Bundled(_) => None,
        }
    }

    /// The first network release accepts only these three names.
    pub fn legacy(&self) -> bool {
        matches!(self.original(), Some(Original::Pip | Original::Glint | Original::Wisp))
    }

    /// Reject malformed motion before forwarding it or applying it to a scene.
    fn valid(&self) -> bool {
        if let Identity::Bundled(name) = &self.identity
            && (name.is_empty() || name.contains(['/', '\\', ':', '\0']) || name == "." || name == "..")
        {
            return false;
        }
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
    /// Unnamed effects and flights that cannot enter the send queue wrap at home.
    pub fn send_flights(&mut self, now: Duration, mut send: impl FnMut(Flight) -> bool) -> usize {
        let mut sent = 0;
        let mut pending = Vec::new();
        self.advance_with(now, true, |scene| {
            scene.step(false, |member, offset| {
                let sprite = &member.body.player.sprite;
                let identity = match (&sprite.source, sprite.fingerprint) {
                    (Some(Source::Original(original)), _) => Identity::Bundled(original.name().into()),
                    (_, Some(hash)) => Identity::Custom(hash),
                    _ => return false,
                };
                pending.push((member.id, identity, offset));
                true
            });
            for (id, identity, offset) in pending.drain(..) {
                let i = scene.index(id).unwrap();
                let member = &scene.members[i];
                let body = &member.body;
                let player = &body.player;
                let phase = player.elapsed(scene.tick).as_millis() % player.clip.duration().as_millis().max(1);
                let flight = Flight {
                    identity,
                    passage: scene.desktop.passage(member.before, body.collider(), offset),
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

    /// Reuse a local copy already in the scene without loading another sheet.
    pub fn find_sprite(&self, hash: Fingerprint) -> Option<Sprite> {
        self.members.iter().find(|m| m.body.player.sprite.fingerprint == Some(hash)).map(|m| m.body.sprite())
    }

    /// Admit a visitor using the receiving desktop's current edges and cast limit.
    pub fn arrive(&mut self, flight: Flight, sprite: &Sprite) -> Option<Id> {
        let matches = match &flight.identity {
            Identity::Bundled(name) => matches!(sprite.source(), Some(Source::Original(original)) if original.name() == name),
            Identity::Custom(hash) => sprite.fingerprint().as_ref() == Some(hash),
        };
        if !matches || !self.can_add(1) || !flight.valid() {
            return None;
        }
        let (w, h) = sprite.dimensions();
        let size = Point { x: w.into(), y: h.into() };
        if !flight.passage.crosses(size, flight.travel) {
            return None;
        }
        let at = self.desktop.arrival(flight.passage, size)?;
        // A visitor can arrive before the first connected physics tick.
        self.desktop.environment.online = true;
        let mut body = Character::at(sprite, &self.desktop, (0, 0), Some(flight.pose), self.tick);
        body.placement = super::Placement::Live;
        body.player.phase = Duration::from_millis(flight.phase_ms.into());
        body.velocity = Point { x: flight.velocity[0], y: flight.velocity[1] };
        body.position = at;
        let id = self.insert(body, flight.roaming.then(|| fastrand::u64(..)), self.tick);
        let i = self.members.len() - 1;
        self.members[i].body.position = Point { x: at.x + flight.travel[0], y: at.y + flight.travel[1] };
        self.enter(i, Point::default());
        self.welcome(i);
        self.finish(self.tick);
        Some(id)
    }
}
