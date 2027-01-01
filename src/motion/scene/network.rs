//! Local simulation of desktops on one clock. No sockets or file transfers.

use super::{Desktop, Duration, Id, Member, Point, STEP, Scene, ScreenEdges};
use crate::terrain::Passage;

/// A desktop's identity for as long as it stays connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer(u64);

/// A character changed desktops and acquired a new scene-local handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crossing {
    /// The departure desktop and retired handle.
    pub from: (Peer, Id),
    /// The receiving desktop and current handle.
    pub to: (Peer, Id),
    /// Time of the physics step that crossed the edge.
    pub at: Duration,
}

struct Node {
    peer: Peer,
    scene: Scene,
    incoming: Vec<(Member, Point)>,
}

impl Node {
    fn send(&mut self, id: Id, offset: Point, target: &mut Node) -> Option<Crossing> {
        let home = &mut self.scene;
        let i = home.index(id).unwrap();
        let away = &mut target.scene;
        let body = &mut home.members[i].body;
        if let Some(hash) = body.player.sprite.fingerprint {
            // The single-clock simulation has only the sprites in each scene.
            // Rebind to the destination's copy so local paths and credits stay local.
            let Some(local) = away.find_sprite(hash) else {
                home.enter(i, offset);
                return None;
            };
            let mut player = local.play(body.pose);
            player.phase = body.player.elapsed(home.tick);
            player.started = home.tick;
            body.player = player;
        }
        let mut visitor = home.members.remove(i);
        home.dirty = true;
        let passage = home.desktop.passage(visitor.before, visitor.body.collider(), offset);
        let at = away.desktop.arrival(passage, visitor.body.size).filter(|_| away.can_add(target.incoming.len() + 1))?;
        let shift = Point { x: at.x - visitor.before.x, y: at.y - visitor.before.y };
        visitor.id = away.next_id();
        visitor.body.controls = None;
        let crossing = Crossing { from: (self.peer, id), to: (target.peer, visitor.id), at: home.tick };
        target.incoming.push((visitor, shift));
        Some(crossing)
    }
}

/// A ring of independent scenes, ordered by arrival. Advance them together with [Network::advance].
#[derive(Default)]
pub struct Network {
    peers: Vec<Node>,
    serial: u64,
    now: Duration,
    tick: Duration,
}

// The original desktop counted up as positive. Screen coordinates count down.
// A corner follows the horizontal link and then the vertical link.
pub(super) fn destination(index: usize, count: usize, [dx, dy]: [i8; 2]) -> usize {
    let stride = if count == 2 { 1 } else { 2 };
    (index as isize + dx as isize - stride * dy as isize).rem_euclid(count as isize) as usize
}

impl Network {
    /// Join at the end of the ring with all four edges open.
    pub fn join(&mut self, desktop: Desktop) -> Peer {
        self.serial += 1;
        let peer = Peer(self.serial);
        let mut scene = Scene::new(desktop);
        scene.desktop.environment.online = true;
        scene.now = self.now;
        scene.tick = self.tick;
        scene.set_screen_edges(ScreenEdges::Wrap);
        self.peers.push(Node { peer, scene, incoming: Vec::new() });
        peer
    }

    /// Disconnect and keep the local scene, including any visitors.
    pub fn leave(&mut self, peer: Peer) -> Option<Scene> {
        let index = self.peers.iter().position(|node| node.peer == peer)?;
        let mut scene = self.peers.remove(index).scene;
        scene.desktop.environment.online = false;
        Some(scene)
    }

    /// Look up a connected desktop.
    pub fn scene(&self, peer: Peer) -> Option<&Scene> {
        self.peers.iter().find(|node| node.peer == peer).map(|node| &node.scene)
    }

    /// Supply local input, adjust settings or add characters between advances.
    pub fn scene_mut(&mut self, peer: Peer) -> Option<&mut Scene> {
        self.peers.iter_mut().find(|node| node.peer == peer).map(|node| &mut node.scene)
    }

    /// Advance every desktop to a monotonic time. A custom pack needs a matching copy in the receiving scene.
    pub fn advance(&mut self, now: Duration) -> Vec<Crossing> {
        self.now = now;
        self.tick = self.tick.max(now.saturating_sub(STEP * 32));
        let count = self.peers.len();
        let mut pending = Vec::new();
        let mut crossings = Vec::new();
        while self.tick + STEP <= now {
            self.tick += STEP;
            // Sample even a sleeping desktop's silhouettes before an arrival can touch them.
            // Finish every outgoing sweep first so a visitor never moves twice in one tick.
            for (index, Node { scene, .. }) in self.peers.iter_mut().enumerate() {
                scene.tick = self.tick;
                scene.step(count == 1, |member, offset| {
                    let target = destination(index, count, Passage::direction(offset));
                    if target == index || !member.can_travel() {
                        return false;
                    }
                    pending.push((index, target, member.id, offset));
                    true
                });
            }
            for (index, target, id, offset) in pending.drain(..) {
                let [home, away] = self.peers.get_disjoint_mut([index, target]).unwrap();
                crossings.extend(home.send(id, offset, away));
            }
            // Opposite throws pass in transit. Neither should meet a departing character.
            for Node { scene, incoming, .. } in &mut self.peers {
                for (visitor, shift) in incoming.drain(..) {
                    scene.members.push(visitor);
                    let i = scene.members.len() - 1;
                    scene.enter(i, shift);
                    scene.welcome(i);
                    scene.dirty = true;
                }
                scene.finish(self.tick);
            }
        }
        for Node { scene, .. } in &mut self.peers {
            scene.now = now;
            scene.finish(now);
        }
        crossings
    }
}
