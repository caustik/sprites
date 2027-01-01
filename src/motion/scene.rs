//! One timeline for all moving characters, independent of presentation and wall time.

mod encounters;
mod flight;
mod network;
mod stardust;
pub use flight::Flight;
pub use network::{Crossing, Network, Peer};

use super::{Character, Controls, Desktop, Duration, Placement, Point, STEP, Sample, Sprite, State};
use crate::{Facing, Gravity, ScreenEdges, Shape, Source};
use stardust::Stardust;
use std::sync::Arc;

/// Commands available to the desktop menu and other front ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Start or stop roaming.
    Roam,
    /// Freeze in place or return to the simulation.
    Physics,
    /// Launch from a supporting surface.
    Jump,
    /// Pass through the current window ledge.
    DropThrough,
    /// Add independent instances of the same pack.
    Duplicate(usize),
}

/// Stable handle for one live instance. Handles are never reused within a scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id(u64);

pub(super) struct Member {
    pub(super) id: Id,
    pub(super) body: Character,
    pub(super) before: Point,
    continuous: bool,
    trail: Option<Box<Stardust>>,
    pub(super) was_on: Option<Id>,
    pub(super) shape: Arc<Shape>,
    next_shape: Option<Duration>,
    pub(super) swept_x: std::ops::Range<f64>,
    seed: Option<u64>,
}

impl Member {
    // Only interpolate a continuous sweep. At a wrap, enter() has already
    // translated both endpoints to the incoming side of the desktop.
    fn display_position(&self, fraction: f64) -> (i32, i32) {
        let body = &self.body;
        if !self.continuous || body.held() || !body.physics() || body.next_step.is_none() {
            return body.position();
        }
        let axis = |from: f64, to: f64, velocity: f64| {
            // A landing or stop should touch the surface immediately.
            let at = if velocity == 0.0 { to } else { from + fraction * (to - from) };
            at.round() as i32
        };
        (axis(self.before.x, body.position.x, body.velocity.x), axis(self.before.y, body.position.y, body.velocity.y))
    }

    fn matches(&self, sprite: &Sprite) -> bool {
        let pack = &self.body.player.sprite;
        Arc::ptr_eq(pack, &sprite.0) || (pack.source.is_some() && pack.source == sprite.0.source)
    }

    fn can_travel(&self) -> bool {
        let pack = &self.body.player.sprite;
        pack.fingerprint.is_some() || matches!(pack.source, Some(Source::Original(_)))
    }

    fn crossing(&self, desktop: &Desktop) -> Option<Point> {
        if self.before == self.body.position || !self.body.physics() || self.body.held() {
            return None;
        }
        desktop.wrap_offset(self.before, self.body.position, self.body.collider())
    }

    fn enter(&mut self, desktop: &Desktop, time: Duration, Point { x, y }: Point) {
        self.trail = None;
        let target = self.body.position;
        self.before.x += x;
        self.before.y += y;
        self.was_on = None;
        self.body.support = None;
        self.body.position = self.before;
        let grounded = self.body.travel(desktop, Point { x: target.x + x, y: target.y + y });
        self.body.update_pose(desktop, grounded, time);
        self.sample_shape(time);
    }

    pub(super) fn sample_shape(&mut self, time: Duration) {
        (self.shape, self.next_shape) = self.body.player.shape(time);
        // Most pairs on a desktop are far apart horizontally. Reject them before
        // computing the full sweep, including the whole path of a fast throw.
        self.swept_x = self.shape.bounds.map_or(0.0..0.0, |bounds| {
            (self.before.x.min(self.body.position.x) + bounds.left)..(self.before.x.max(self.body.position.x) + bounds.right)
        });
    }
}

/// A desktop of independent characters sharing decoded packs and a collision clock.
pub struct Scene {
    desktop: Desktop,
    members: Vec<Member>,
    contact_order: Vec<usize>,
    sprite_limit: usize,
    serial: u64,
    now: Duration,
    tick: Duration,
    dirty: bool,
}

impl Scene {
    /// Start at time zero.
    pub fn new(desktop: Desktop) -> Self {
        Self {
            desktop,
            members: Vec::new(),
            contact_order: Vec::new(),
            sprite_limit: Self::MAX_CHARACTERS,
            serial: 0,
            now: Duration::ZERO,
            tick: Duration::ZERO,
            dirty: false,
        }
    }

    /// Whether characters with Roam enabled may move on their own.
    pub fn auto_move(&self) -> bool {
        self.desktop.environment.auto_move
    }

    /// Suspend autonomous decisions without freezing physics, animation or player input.
    pub fn set_auto_move(&mut self, enabled: bool) {
        if self.auto_move() == enabled {
            return;
        }
        self.desktop.environment.auto_move = enabled;
        for member in &mut self.members {
            let body = &mut member.body;
            let Some(roam) = &mut body.roam else { continue };
            if enabled {
                // A long quiet spell must not trigger every overdue decision at once.
                roam.pause(self.now);
            }
            if body.player.sprite.behavior.fly && body.physics() && !body.held() {
                body.next_step.get_or_insert(self.now + STEP);
            }
        }
    }

    /// Gravity applies to all live characters, including future arrivals.
    pub fn gravity(&self) -> Gravity {
        self.desktop.environment.gravity
    }

    /// Change the pull without stopping a throw or releasing a grab.
    pub fn set_gravity(&mut self, gravity: Gravity) {
        if self.gravity() == gravity {
            return;
        }
        for member in &mut self.members {
            let body = &mut member.body;
            let pulled = body.gravity(&self.desktop) == Gravity::Mouse;
            if let Some(roam) = &mut body.roam
                && (pulled || roam.hop.is_some())
            {
                roam.pause(self.now);
            }
            if body.physics() && !body.held() {
                body.next_step.get_or_insert(self.now + STEP);
            }
        }
        self.desktop.environment.gravity = gravity;
        self.desktop.environment.cursor = None;
    }

    /// Only grabs and mouse gravity need pointer samples outside a sprite window.
    pub fn needs_cursor(&self) -> bool {
        self.members.iter().any(|m| m.body.held() || (self.gravity() == Gravity::Mouse && m.body.tangible()))
    }

    /// Supply a physical pointer position for mouse gravity, or None if unavailable.
    pub fn set_cursor(&mut self, cursor: Option<(i32, i32)>) {
        self.desktop.environment.cursor = cursor.map(Point::from);
    }

    /// Current behavior at the outer edges of the displays.
    pub fn screen_edges(&self) -> ScreenEdges {
        self.desktop.environment.edges
    }

    /// Change the desktop boundaries. Bring partial crossings back inside solid edges.
    pub fn set_screen_edges(&mut self, edges: ScreenEdges) {
        if self.screen_edges() == edges {
            return;
        }
        self.desktop.environment.edges = edges;
        for member in &mut self.members {
            member.continuous = false;
            member.body.reposition(&self.desktop, &[], true, self.now);
        }
        self.dirty = true;
    }

    /// Maximum number of characters admitted by launches and duplication.
    /// Temporary effects can still finish when the scene is full.
    pub const MAX_CHARACTERS: usize = 1024;

    /// Maximum cast size for new arrivals.
    pub fn sprite_limit(&self) -> usize {
        self.sprite_limit
    }

    /// Limit future additions to 1 through MAX_CHARACTERS without evicting anyone.
    pub fn set_sprite_limit(&mut self, limit: usize) {
        self.sprite_limit = limit.clamp(1, Self::MAX_CHARACTERS);
    }

    /// Whether a group of new arrivals fits alongside the current cast.
    pub fn can_add(&self, count: usize) -> bool {
        count > 0 && self.members.len().saturating_add(count) <= self.sprite_limit
    }

    /// Add one member of a group already admitted with `can_add`. The scene shares ownership of the pack.
    pub fn add(&mut self, sprite: &Sprite, position: (i32, i32), preview: Option<State>, seed: Option<u64>) -> Id {
        let body = Character::at(sprite, &self.desktop, position, preview, self.now);
        self.insert(body, seed, self.now)
    }

    /// Release a library preview from the same position as a desktop drag.
    pub fn place(&mut self, sprite: &Sprite, origin: (i32, i32), seed: Option<u64>) -> Id {
        let mut body = Character::at(sprite, &self.desktop, origin, Some(State::Stand(Facing::Right)), self.now);
        body.position = self.desktop.drag_position(origin.into(), body.collider(), body.player.sprite.behavior.fixed);
        body.launch(Point::default(), &self.desktop, self.now);
        self.insert(body, seed, self.now)
    }

    fn insert(&mut self, mut body: Character, seed: Option<u64>, time: Duration) -> Id {
        if body.placement != Placement::Preview {
            body.set_roaming(seed, time);
        }
        let id = self.next_id();
        let (shape, next_shape) = body.player.shape(time);
        self.members.push(Member {
            id,
            before: body.position,
            continuous: false,
            trail: None,
            was_on: None,
            shape,
            next_shape,
            swept_x: 0.0..0.0,
            body,
            seed,
        });
        self.dirty = true;
        id
    }

    fn next_id(&mut self) -> Id {
        self.serial += 1;
        Id(self.serial)
    }

    // Members stay in insertion order, even when a packed group makes simultaneous contacts.
    fn index(&self, id: Id) -> Option<usize> {
        self.members.binary_search_by_key(&id.0, |m| m.id.0).ok()
    }

    /// Look up a live instance by its stable handle.
    pub fn get(&self, id: Id) -> Option<&Character> {
        self.index(id).map(|i| &self.members[i].body)
    }

    /// Borrow a character and its geometry for pointer input.
    pub fn input(&mut self, id: Id) -> Option<(&mut Character, &Desktop)> {
        let i = self.index(id)?;
        if self.members[i].body.exiting() {
            return None;
        }
        self.dirty = true;
        self.members[i].continuous = false;
        Some((&mut self.members[i].body, &self.desktop))
    }

    /// Give one character keyboard control, or pass None to release focus and all held keys.
    /// Supply the complete held state on each change, after advancing to the event time.
    pub fn control(&mut self, focus: Option<(Id, Controls)>) {
        let mut action = None;
        for member in &mut self.members {
            let body = &mut member.body;
            let keys = focus.filter(|(id, _)| *id == member.id && !body.exiting()).map(|(_, keys)| keys);
            if body.controls == keys {
                continue;
            }
            let previous = body.controls.unwrap_or_default();
            body.controls = keys;
            if !body.physics() || body.held() {
                continue;
            }
            if let Some(keys) = keys {
                if !body.flying(&self.desktop) {
                    action = keys.pressed(previous).map(|command| (member.id, command));
                }
            } else if let Some(roam) = &mut body.roam {
                roam.pause(self.now);
            }
            body.next_step.get_or_insert(self.now + STEP);
        }
        if let Some((id, action)) = action {
            self.perform(id, action);
        }
    }

    /// Only offer meaningful commands. Leave room for transient effects when duplicating.
    pub fn available(&self, id: Id, action: Action) -> bool {
        let Some(body) = self.get(id) else {
            return false;
        };
        if body.exiting() || body.held() {
            return false;
        }
        let behavior = body.player.sprite.behavior;
        match action {
            Action::Roam => body.can_roam() && body.physics(),
            Action::Physics => !behavior.fixed,
            Action::Jump => body.physics() && behavior.jump && body.supported(&self.desktop),
            Action::DropThrough => body.physics() && !behavior.ignore_windows && self.desktop.supports(body.position, body.collider()),
            Action::Duplicate(n) => self.can_add(n) && !body.player.clip.once,
        }
    }

    /// Apply a command to one live character. Stale or unavailable actions have no effect.
    pub fn perform(&mut self, id: Id, action: Action) {
        if !self.available(id, action) {
            return;
        }
        let index = self.index(id).unwrap();
        let member = &mut self.members[index];
        member.continuous = false;
        let body = &mut member.body;
        self.dirty = true;
        match action {
            Action::Roam => {
                member.seed = (!body.roaming()).then_some(self.now.as_millis() as u64 ^ id.0);
                body.set_roaming(member.seed, self.now);
            }
            Action::Physics => {
                if body.physics() {
                    body.pin(&self.desktop, self.now);
                } else {
                    body.placement = Placement::Live;
                    body.launch(Point::default(), &self.desktop, self.now);
                }
            }
            Action::Jump => body.launch(Point { x: body.velocity.x, y: -680.0 }, &self.desktop, self.now),
            Action::DropThrough => {
                // One pixel inside the window is enough to cross this particular ledge.
                body.position.y += 1.0;
                body.launch(Point { x: body.velocity.x, y: 100.0 }, &self.desktop, self.now);
            }
            Action::Duplicate(count) => {
                let pack = body.sprite();
                let (x, y) = body.position();
                let size = body.size;
                let bounds = self.desktop.limits(body.position, body.collider());
                let dir = if bounds.right - body.position.x >= body.position.x - bounds.left { 1 } else { -1 };
                let seed = member.seed;
                let placement = body.placement;
                let pose = (placement == Placement::Preview).then_some(body.pose());
                for i in 0..count as i32 {
                    let dx = dir * (i % 5 + 1) * (size.x as i32 + 10);
                    let dy = -(i / 5) * (size.y as i32 + 10);
                    let pos = (x.saturating_add(dx), y.saturating_add(dy));
                    self.add(&pack, pos, pose, seed.map(|s| s.wrapping_add(self.serial)));
                    if placement == Placement::Pinned {
                        self.members.last_mut().unwrap().body.pin(&self.desktop, self.now);
                    }
                }
            }
        }
    }

    /// Play any final pose or fade and release children once playback finishes.
    pub fn destroy(&mut self, id: Id) {
        if let Some(i) = self.index(id) {
            self.members[i].body.destroy(self.now);
            self.dirty = true;
        }
    }

    /// Immediately remove a character without triggering any effects.
    pub fn remove(&mut self, id: Id) {
        self.members.retain(|m| m.id != id);
        self.dirty = true;
    }

    /// Count all live copies, including the selected character and separate loads of its definition.
    pub fn count_type(&self, id: Id) -> usize {
        let Some(body) = self.get(id) else { return 0 };
        let sprite = body.sprite();
        self.members.iter().filter(|m| m.matches(&sprite)).count()
    }

    /// Immediately remove every instance of the same definition without triggering effects.
    pub fn remove_type(&mut self, id: Id) {
        let Some(body) = self.get(id) else { return };
        let sprite = body.sprite();
        self.members.retain(|m| !m.matches(&sprite));
        self.dirty = true;
    }

    /// Update every character against the same snapshot.
    pub fn relayout(&mut self, mut desktop: Desktop) {
        desktop.environment = self.desktop.environment;
        let same_displays = desktop.same_displays(&self.desktop);
        let edges = desktop.moving_edges(&self.desktop);
        let mut stacked = false;
        for m in &mut self.members {
            m.continuous = false;
            m.before = m.body.position;
            m.was_on = m.body.support;
            stacked |= m.was_on.is_some();
            if !same_displays {
                m.trail = None;
            }
            m.body.reposition(&desktop, &edges, same_displays, self.now);
        }
        if same_displays && stacked {
            self.reposition_stacks(&desktop);
        }
        self.desktop = desktop;
        self.dirty = true;
    }

    // A rising window can cross an entire tower in one snapshot. A retreating
    // window must release everyone together without pulling them along.
    fn reposition_stacks(&mut self, desktop: &Desktop) {
        self.order_contacts();
        for &i in &self.contact_order {
            let member = &self.members[i];
            let Some(j) = member.was_on.and_then(|id| self.index(id)) else { continue };
            let base = &self.members[j];
            if !base.body.tangible() || base.body.position.x != base.before.x || member.body.position.x != member.before.x {
                continue;
            }
            let rise = base.before.y - base.body.position.y;
            let y = member.before.y - rise;
            if rise > 0.0 && y < member.body.position.y && y >= desktop.travel_limits(member.before, member.body.collider()).top {
                let member = &mut self.members[i];
                member.body.position.y = y;
                member.body.support = member.was_on;
                member.body.update_pose(desktop, true, self.now);
            } else if base.body.gravity(desktop) == Gravity::On && !base.body.supported(desktop) {
                let body = &mut self.members[i].body;
                body.support = None;
                body.update_pose(desktop, body.supported(desktop), self.now);
            }
        }
    }

    // An animation can remove support or touch a collector even when nobody moves.
    fn shape_due(&self, member: &Member, time: Duration) -> bool {
        self.members.len() > 1 && member.body.tangible() && member.next_shape.is_some_and(|end| end <= time)
    }

    /// Advance physics and resolve contacts before exposing the next frame.
    pub fn advance(&mut self, now: Duration) {
        self.advance_local(now, false);
    }

    /// Keep the same character and controls across a wrap. A lone online desktop still shows stardust.
    pub fn advance_local(&mut self, now: Duration, online: bool) {
        self.advance_with(now, online, |scene| {
            let due = |m: &Member| m.body.deadline(&scene.desktop).is_some_and(|t| t <= scene.tick) || scene.shape_due(m, scene.tick);
            if scene.dirty || scene.members.iter().any(due) {
                scene.step(online, |_, _| false);
            }
        });
    }

    fn advance_with(&mut self, now: Duration, online: bool, mut step: impl FnMut(&mut Scene)) {
        self.desktop.environment.online = online;
        self.now = now;
        self.tick = self.tick.max(now.saturating_sub(STEP * 32));
        while self.tick + STEP <= now {
            self.tick += STEP;
            step(self);
            self.finish(self.tick);
        }
        self.finish(now);
    }

    // Settle lower contacts first. A rebound can otherwise drive a base through
    // the next character after that pair has already been resolved.
    fn order_contacts(&mut self) {
        self.contact_order.clear();
        self.contact_order.extend((0..self.members.len()).filter(|&i| self.members[i].body.tangible()));
        let feet = |i: usize| self.members[i].before.y + self.members[i].body.collider().bounds.bottom;
        self.contact_order.sort_unstable_by(|&a, &b| feet(b).total_cmp(&feet(a)).then(a.cmp(&b)));
    }

    fn step(&mut self, solo: bool, mut depart: impl FnMut(&Member, Point) -> bool) {
        self.dirty = false;
        self.update_encounters();
        for member in &mut self.members {
            member.continuous = true;
            member.before = member.body.position;
            member.was_on = member.body.support;
            member.body.advance(&self.desktop, self.tick);
            // Resting actors stay still while contacts are rechecked. Applying
            // gravity first would move a stack until the bottom pair is solved.
            member.body.support = None;
            member.sample_shape(self.tick);
        }
        self.order_contacts();
        super::contacts::resolve(&mut self.members, &self.contact_order, &self.desktop, self.tick);
        // Finish the outgoing sweep first. Only the part of the trajectory
        // that enters on the other side can hit anything there.
        if self.screen_edges() != ScreenEdges::Bounce {
            for i in 0..self.members.len() {
                let member = &self.members[i];
                if let Some(offset) = member.crossing(&self.desktop)
                    && !depart(member, offset)
                {
                    self.enter(i, offset);
                    if solo && self.members[i].can_travel() {
                        self.start_trail(i);
                    }
                }
            }
        }
        for i in 0..self.members.len() {
            let member = &mut self.members[i];
            let body = &mut member.body;
            if let Some(trail) = &mut member.trail {
                trail.follow(body, self.tick);
            }
            if body.support == member.was_on {
                continue;
            }
            // A new stack can sleep as soon as the contact settles.
            if let Some(support) = body.support {
                self.passenger(i, support);
            } else if body.next_step.is_none() && body.tangible() {
                body.update_pose(&self.desktop, body.supported(&self.desktop), self.tick);
            }
        }
    }

    fn enter(&mut self, i: usize, offset: Point) {
        let (previous, tail) = self.members.split_at_mut(i);
        let (member, following) = tail.split_first_mut().unwrap();
        member.enter(&self.desktop, self.tick, offset);
        for other in previous.iter_mut().chain(following) {
            member.collide(other, &self.desktop, self.tick);
        }
    }

    fn start_trail(&mut self, i: usize) {
        let member = &mut self.members[i];
        member.trail = Some(Box::new(Stardust::new(&self.desktop, &member.body, self.tick)));
    }

    fn finish(&mut self, time: Duration) {
        let mut children = Vec::new();
        let count = self.members.len();
        self.members.retain_mut(|member| {
            if member.trail.as_ref().is_some_and(|trail| trail.finished(time)) {
                member.trail = None;
            }
            let actor = &member.body;
            let Some(end) = actor.end().filter(|end| *end <= time) else {
                return true;
            };
            if actor.placement != Placement::Preview {
                let (x, y) = actor.position();
                for spawn in &actor.player.sprite.children {
                    let origin = (x.saturating_add(spawn.offset.0), y.saturating_add(spawn.offset.1));
                    children.push((spawn.clone(), origin, member.seed, end));
                }
            }
            false
        });
        self.dirty |= self.members.len() != count;
        for (spawn, origin, seed, time) in children {
            let body = Character::at(&spawn.sprite, &self.desktop, origin, None, time);
            // Let one-shot effects finish even if the user lowered the limit mid-farewell.
            if !body.player.clip.once && !self.can_add(1) {
                continue;
            }
            self.insert(body, seed.map(|s| s.wrapping_add(self.serial)), time);
            if spawn.burst {
                let (effect, others) = self.members.split_last_mut().unwrap();
                let center = effect.body.center();
                let radius = effect.body.size.x.hypot(effect.body.size.y) * 2.0;
                for target in others {
                    target.body.react(center, radius, &self.desktop, time);
                }
            }
        }
    }

    /// Whether movement, a grab or an arrival needs continuous presentation.
    pub fn in_motion(&self) -> bool {
        self.members.iter().any(|m| m.trail.is_some() || m.body.held() || (m.body.physics() && m.body.next_step.is_some()))
    }

    /// Visible instances with physical positions and their next wake deadlines.
    pub fn frames(&self) -> impl Iterator<Item = (Id, (i32, i32), Sample)> + '_ {
        self.display_frames(false)
    }

    /// Optionally interpolate the last completed step for a display refresh.
    /// Pose timing, collisions and transfers always use the simulation clock.
    pub fn display_frames(&self, interpolate: bool) -> impl Iterator<Item = (Id, (i32, i32), Sample)> + '_ {
        let fraction = self.now.saturating_sub(self.tick).div_duration_f64(STEP);
        self.members.iter().filter_map(move |m| {
            let mut sample = m.body.frame(&self.desktop, self.now, self.tick + STEP)?;
            if self.dirty || m.trail.is_some() || self.shape_due(m, self.now) {
                let wake = self.tick + STEP - self.now;
                sample.remaining = Some(sample.remaining.map_or(wake, |r| r.min(wake)));
            }
            let at = if interpolate { m.display_position(fraction) } else { m.body.position() };
            Some((m.id, at, sample))
        })
    }
}
