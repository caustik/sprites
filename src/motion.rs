//! Coordinates are physical desktop pixels, positive down. Only presentation rounds them.

mod contacts;
mod lifecycle;
mod scene;
pub use scene::{Action, Crossing, Flight, Id, Network, Peer, Scene};

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use crate::roam::Roam;
use crate::terrain::{Collider, MovingEdge, Point};
use crate::{Desktop, Facing, Gravity, Player, Sample, Sprite, State};

const STEP: Duration = Duration::from_millis(8);
const THROW_WINDOW: Duration = Duration::from_millis(70);
const GRAVITY: f64 = 2100.0;
const MAX_SPEED: f64 = 2400.0;
const CONTROL_SPEED: f64 = 210.0;
const BOUNCE_THRESHOLD: f64 = 400.0;
const GROUND_FRICTION: f64 = 1200.0;

/// Held controls for the focused character. Opposite directions cancel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Controls {
    /// Move left.
    pub left: bool,
    /// Move right.
    pub right: bool,
    /// Lift while held, or ascend in flight.
    pub up: bool,
    /// Drop through a ledge on press and accelerate down while held.
    pub down: bool,
    /// Jump once on press.
    pub jump: bool,
}

impl Controls {
    // Jump and drop are edge-triggered. The scene checks whether the action is available.
    fn pressed(self, previous: Self) -> Option<Action> {
        if self.jump && !previous.jump {
            Some(Action::Jump)
        } else if self.down && !previous.down && !self.up {
            Some(Action::DropThrough)
        } else {
            None
        }
    }

    fn steer(self, velocity: &mut Point, flying: bool, lift: bool, gravity: f64, walk_multiplier: f64) {
        let horizontal = f64::from(i32::from(self.right) - i32::from(self.left));
        let vertical = f64::from(i32::from(self.down) - i32::from(self.up));
        let dt = STEP.as_secs_f64();
        let impulse = 1800.0 * dt;
        let rise = -350.0;
        if horizontal != 0.0 || flying {
            velocity.x += (horizontal * CONTROL_SPEED * walk_multiplier - velocity.x).clamp(-impulse, impulse);
        }
        if flying {
            velocity.y += (vertical * CONTROL_SPEED - velocity.y).clamp(-impulse, impulse);
        } else if vertical < 0.0 && lift && velocity.y >= rise {
            // Counter gravity for this step without slowing a faster upward throw.
            velocity.y = (velocity.y - impulse).max(rise) - gravity * dt;
        } else if vertical > 0.0 {
            velocity.y += impulse;
        }
    }
}

/// A pointer-down position and the drag distances in effect at that press.
#[derive(Clone, Copy)]
pub struct PointerPress {
    /// Screen coordinates in physical pixels.
    pub position: (i32, i32),
    /// Horizontal and vertical distances that start a drag, in pixels.
    pub threshold: (u32, u32),
}

impl PointerPress {
    /// Moving far enough on either axis starts a drag.
    pub fn moved(self, (x, y): (i32, i32)) -> bool {
        x.abs_diff(self.position.0) >= self.threshold.0 || y.abs_diff(self.position.1) >= self.threshold.1
    }
}

impl From<(i32, i32)> for PointerPress {
    fn from(position: (i32, i32)) -> Self {
        // Scripted input has no window system to supply drag distances.
        Self { position, threshold: (4, 4) }
    }
}

struct Grab {
    press: PointerPress,
    offset: Point,
    moved: bool,
    history: VecDeque<(Duration, Point)>,
}

impl Grab {
    fn record(&mut self, now: Duration, position: Point) {
        // A pause before release must shed the momentum from the preceding sweep.
        while self.history.front().is_some_and(|(time, _)| now.saturating_sub(*time) > THROW_WINDOW) {
            self.history.pop_front();
        }
        if self.history.back().is_some_and(|(time, _)| *time == now) {
            self.history.pop_back();
        }
        self.history.push_back((now, position));
    }

    fn velocity(&self) -> Point {
        let (start, first) = self.history[0];
        let (end, last) = self.history[self.history.len() - 1];
        let dx = last.x - first.x;
        let dy = last.y - first.y;
        // Cap the speed of a very fast flick without changing its direction.
        let seconds = end.saturating_sub(start).max(STEP).as_secs_f64().max(dx.hypot(dy) / MAX_SPEED);
        Point { x: dx / seconds, y: dy / seconds }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Placement {
    Live,
    Preview,
    Pinned,
}

/// One independently moving instance of a decoded sprite.
pub struct Character {
    player: Player,
    size: Point,
    position: Point,
    velocity: Point,
    pose: State,
    next_step: Option<Duration>,
    grab: Option<Grab>,
    placement: Placement,
    support: Option<Id>,
    roam: Option<Roam>,
    controls: Option<Controls>,
    exit: Option<lifecycle::Exit>,
}

impl Character {
    /// Start a drop at time zero, or pin a requested preview pose until the first drag.
    pub fn new(sprite: &Sprite, desktop: &Desktop, origin: (i32, i32), preview: Option<State>) -> Self {
        Self::at(sprite, desktop, origin, preview, Duration::ZERO)
    }

    fn at(sprite: &Sprite, desktop: &Desktop, origin: (i32, i32), preview: Option<State>, now: Duration) -> Self {
        let (width, height) = sprite.dimensions();
        let size = Point { x: width.into(), y: height.into() };
        let origin = origin.into();
        let pose = preview.unwrap_or(State::Stand(Facing::Right));
        let mut character = Self {
            player: sprite.play(pose),
            size,
            position: origin,
            velocity: Point::default(),
            pose,
            next_step: None,
            grab: None,
            placement: if preview.is_some() { Placement::Preview } else { Placement::Live },
            support: None,
            roam: None,
            controls: None,
            exit: None,
        };
        character.position = desktop.limits(origin, character.collider()).clamp(origin);
        character.player.started = now;
        if preview.is_none() {
            character.launch(Point::default(), desktop, now);
        }
        character
    }

    /// A shared handle to the definition loaded for this character.
    pub fn sprite(&self) -> Sprite {
        Sprite(Arc::clone(&self.player.sprite))
    }

    /// Whether this instance participates in motion and contacts.
    pub fn physics(&self) -> bool {
        self.placement == Placement::Live && !self.player.sprite.behavior.fixed && !self.exiting()
    }

    /// Whether the pack declares a movement action.
    pub fn can_roam(&self) -> bool {
        let behavior = self.player.sprite.behavior;
        !behavior.fixed && (behavior.walk || behavior.fly)
    }

    /// Enable independent movement with a repeatable seed, or let a character settle.
    pub fn set_roaming(&mut self, seed: Option<u64>, now: Duration) {
        self.roam = seed.filter(|_| self.can_roam()).map(|seed| Roam::new(seed, now));
        if self.player.sprite.behavior.fly && self.physics() {
            self.next_step = Some(now + STEP);
        }
    }

    /// This character's preference. Focus and the global Auto move switch can suspend it.
    pub fn roaming(&self) -> bool {
        self.roam.is_some()
    }

    /// Current top-left corner in physical pixels.
    pub fn position(&self) -> (i32, i32) {
        (self.position.x.round() as i32, self.position.y.round() as i32)
    }

    /// Requested motion pose, before the pack's artwork fallbacks.
    pub fn pose(&self) -> State {
        self.pose
    }

    /// True from pointer press through release or cancellation.
    pub fn held(&self) -> bool {
        self.grab.is_some()
    }

    /// Resolve a change in display or window geometry without attaching to a ledge.
    pub fn relayout(&mut self, previous: &Desktop, desktop: &Desktop, now: Duration) {
        self.reposition(desktop, &desktop.moving_edges(previous), desktop.same_displays(previous), now);
    }

    fn reposition(&mut self, desktop: &Desktop, edges: &[MovingEdge], same_displays: bool, now: Duration) {
        // After a monitor change the pointer and actor can both be relocated.
        // Only motion sampled in the new layout contributes to a throw.
        if let Some(grab) = &mut self.grab {
            if same_displays {
                return;
            }
            grab.history.clear();
        }
        let free = self.physics() && !self.held();
        let collider = self.collider();
        let old = self.position;
        let mut target = old;
        // Windows relocated by a new display layout never crossed the intervening space.
        if same_displays && free && !self.player.sprite.behavior.ignore_windows {
            for edge in edges {
                edge.push(old, collider, self.pass_sides(), &mut target);
            }
        }
        let bounds = if same_displays && free { desktop.travel_limits(old, collider) } else { desktop.limits(old, collider) };
        self.position = bounds.clamp(target);
        if !free {
            return;
        }
        let dx = self.position.x - old.x;
        let dy = self.position.y - old.y;
        if dx * self.velocity.x < 0.0 {
            self.velocity.x = 0.0;
        }
        if dy * self.velocity.y < 0.0 {
            self.velocity.y = 0.0;
        }
        if dy != 0.0 {
            self.support = None;
        }
        let grounded = self.velocity.y == 0.0 && self.supported(desktop);
        if dx != 0.0 || dy != 0.0 || (!grounded && self.next_step.is_none()) {
            self.update_pose(desktop, grounded, now);
        }
    }

    fn collider(&self) -> Collider<'_> {
        Collider::new(self.size, self.player.sprite.fixtures.as_deref())
    }

    fn pass_sides(&self) -> bool {
        self.controls.is_some_and(|keys| keys != Controls::default())
    }

    fn active_roam(&self, desktop: &Desktop) -> Option<&Roam> {
        self.roam.as_ref().filter(|_| desktop.environment.auto_move && self.controls.is_none())
    }

    fn flying(&self, desktop: &Desktop) -> bool {
        self.player.sprite.behavior.fly && (self.controls.is_some() || self.active_roam(desktop).is_some())
    }

    fn gravity(&self, desktop: &Desktop) -> Gravity {
        match desktop.environment.gravity {
            Gravity::On if self.flying(desktop) => Gravity::Off,
            Gravity::Mouse if self.player.sprite.behavior.ignore_sprites => Gravity::Off,
            gravity => gravity,
        }
    }

    fn supported(&self, desktop: &Desktop) -> bool {
        let collider = self.collider();
        self.support.is_some()
            || desktop.on_floor(self.position, collider)
            || (!self.player.sprite.behavior.ignore_windows && desktop.supports(self.position, collider))
    }

    /// Pick up at the grabbed pixel, without snapping the character to the pointer.
    pub fn press(&mut self, pointer: impl Into<PointerPress>, now: Duration) {
        let press = pointer.into();
        let start = Point::from(press.position);
        let offset = Point { x: start.x - self.position.x, y: start.y - self.position.y };
        self.grab = Some(Grab { press, offset, moved: false, history: VecDeque::from([(now, self.position)]) });
    }

    /// Begin a grab at the displayed pixels, which can trail a fast-moving body by one step.
    pub fn press_displayed(&mut self, pointer: impl Into<PointerPress>, position: (i32, i32), now: Duration) {
        if self.position() != position {
            self.position = Point::from(position);
        }
        self.press(pointer, now);
    }

    /// Follow the pointer, keeping a small movement threshold for clicks.
    pub fn drag(&mut self, pointer: (i32, i32), desktop: &Desktop, now: Duration) {
        let Some(mut grab) = self.grab.take() else { return };
        grab.moved |= grab.press.moved(pointer);
        if grab.moved {
            let cursor = Point::from(pointer);
            let target = Point { x: cursor.x - grab.offset.x, y: cursor.y - grab.offset.y };
            let fixed = self.placement == Placement::Pinned || self.player.sprite.behavior.fixed;
            self.position = desktop.drag_position(target, self.collider(), fixed);
        }
        grab.record(now, self.position);
        if grab.moved {
            self.select(State::Stand(self.facing()), now);
        }
        self.grab = Some(grab);
    }

    /// Throw using the recent drag path, or cycle the preview pose on a stationary click.
    pub fn release(&mut self, pointer: (i32, i32), desktop: &Desktop, now: Duration) {
        self.drag(pointer, desktop, now);
        let Some(grab) = self.grab.take() else { return };
        if let Some(roam) = &mut self.roam {
            roam.pause(now);
        }
        if grab.moved || self.next_step.is_some() || (self.controls.is_some() && self.physics()) {
            self.launch(grab.velocity(), desktop, now);
        } else {
            use Facing::*;
            let next = match self.pose {
                State::Stand(Right) => State::Walk(Right),
                State::Walk(Right) => State::Walk(Left),
                State::Walk(Left) => State::Stand(Left),
                _ => State::Stand(Right),
            };
            self.select(next, now);
        }
    }

    /// Losing capture drops the character without interpreting the interruption as a throw.
    pub fn cancel(&mut self, desktop: &Desktop, now: Duration) {
        if self.grab.take().is_some_and(|grab| grab.moved || self.physics()) {
            self.position = desktop.limits(self.position, self.collider()).clamp(self.position);
            if let Some(roam) = &mut self.roam {
                roam.pause(now);
            }
            self.launch(Point::default(), desktop, now);
        }
    }

    fn pin(&mut self, desktop: &Desktop, now: Duration) {
        self.position = desktop.limits(self.position, self.collider()).clamp(self.position);
        self.placement = Placement::Pinned;
        self.next_step = None;
        self.support = None;
        self.velocity = Point::default();
        self.select(State::Stand(self.facing()), now);
    }

    fn launch(&mut self, velocity: Point, desktop: &Desktop, now: Duration) {
        if self.placement == Placement::Preview {
            self.placement = Placement::Live;
        }
        if !self.physics() {
            return;
        }
        if let Some(roam) = &mut self.roam {
            roam.hop = None;
        }
        self.support = None;
        self.velocity = velocity;
        self.update_pose(desktop, self.supported(desktop) && velocity.y == 0.0, now);
    }

    fn select(&mut self, pose: State, now: Duration) {
        if pose != self.pose {
            self.pose = pose;
            self.player.select(pose, now);
        }
    }

    fn facing(&self) -> Facing {
        use State::*;
        match self.pose {
            Default => Facing::Right,
            Stand(side) | Walk(side) | Run(side) | Jump(side) | Fly(side) | Destroy(side) => side,
        }
    }

    fn update_pose(&mut self, desktop: &Desktop, grounded: bool, now: Duration) {
        let side = if self.velocity.x < 0.0 {
            Facing::Left
        } else if self.velocity.x > 0.0 {
            Facing::Right
        } else {
            self.facing()
        };
        let speed = self.velocity.x.abs();
        let clips = &self.player.sprite.clips;
        let flying = self.flying(desktop);
        let pose = if flying {
            State::Fly(side)
        } else if !grounded && clips.contains_key(&State::Jump(side)) {
            State::Jump(side)
        } else if !grounded && clips.contains_key(&State::Fly(side)) {
            State::Fly(side)
        } else if speed >= 300.0 {
            State::Run(side)
        } else if speed > 0.0 {
            State::Walk(side)
        } else {
            State::Stand(side)
        };
        self.select(pose, now);
        self.schedule_step(desktop, grounded, now);
    }

    fn schedule_step(&mut self, desktop: &Desktop, grounded: bool, now: Duration) {
        let steering = self.controls.is_some_and(|keys| keys.left != keys.right || keys.up != keys.down);
        let pulled = match self.gravity(desktop) {
            Gravity::On => !grounded,
            Gravity::Off => false,
            Gravity::Mouse => true,
        };
        self.next_step = (steering || pulled || self.velocity != Point::default()).then_some(now + STEP);
    }

    fn step(&mut self, desktop: &Desktop, time: Duration) {
        let dt = STEP.as_secs_f64();
        let behavior = self.player.sprite.behavior;
        let flying = self.flying(desktop);
        let gravity = self.gravity(desktop);
        let down = if gravity == Gravity::On { GRAVITY } else { 0.0 };
        let can_steer = flying || (self.active_roam(desktop).is_some() && self.velocity.y == 0.0 && self.supported(desktop));
        let on_sprite = self.support.take().is_some();
        let walk_multiplier = if flying { 1.0 } else { self.player.clip.walk_multiplier.min(MAX_SPEED / CONTROL_SPEED) };
        if let Some(keys) = self.controls {
            keys.steer(&mut self.velocity, flying, behavior.jump, down, walk_multiplier);
        } else if desktop.environment.auto_move
            && gravity != Gravity::Mouse
            && let Some(roam) = &mut self.roam
        {
            roam.steer(time, behavior, can_steer, &mut self.velocity, dt, walk_multiplier);
        }
        if gravity == Gravity::Mouse
            && let Some(cursor) = desktop.environment.cursor
        {
            // As in the original, soften the inverse-distance pull inside one
            // world unit. A close pass can turn into an orbit without a singularity.
            let center = self.center();
            let dx = cursor.x - center.x;
            let dy = cursor.y - center.y;
            let radius = 64.0;
            let impulse = GRAVITY * radius * dt / (dx * dx + dy * dy).max(radius * radius);
            self.velocity.x = (self.velocity.x + dx * impulse).clamp(-MAX_SPEED, MAX_SPEED);
            self.velocity.y += dy * impulse;
        }
        self.velocity.y = (self.velocity.y + down * dt).clamp(-MAX_SPEED, MAX_SPEED);
        let target = Point { x: self.position.x + self.velocity.x * dt, y: self.position.y + self.velocity.y * dt };
        let grounded = self.travel(desktop, target);
        if grounded {
            self.slow_on_ground(desktop);
        }
        let supported = grounded || (on_sprite && self.velocity.y >= 0.0);
        // Keep the same feet during a passive drop. A wider jump frame can
        // push a passenger sideways off the edge of its perch.
        let settling = matches!(self.pose, State::Stand(_)) && self.velocity.x == 0.0 && self.velocity.y >= 0.0;
        if settling && !flying && gravity != Gravity::Mouse {
            self.schedule_step(desktop, supported, time);
        } else {
            self.update_pose(desktop, supported, time);
        }
    }

    fn travel(&mut self, desktop: &Desktop, target: Point) -> bool {
        let flying = self.flying(desktop);
        let pass_sides = self.pass_sides();
        self.position = desktop.sweep(self.position, target, self.collider(), self.player.sprite.behavior.ignore_windows, pass_sides);
        let velocity = &mut self.velocity;
        if target.x != self.position.x {
            velocity.x *= if pass_sides { 0.0 } else { -0.45 };
            if let Some(roam) = &mut self.roam {
                roam.pace.x = roam.pace.x.abs() * velocity.x.signum();
            }
        }
        if target.y != self.position.y {
            if flying && let Some(roam) = &mut self.roam {
                roam.pace.y = -roam.pace.y.abs() * velocity.y.signum();
            }
            // Only harder impacts rebound. Small contacts settle instead of vibrating at the floor.
            if velocity.y > BOUNCE_THRESHOLD {
                velocity.x *= 0.90;
            }
            velocity.y = if velocity.y.abs() > BOUNCE_THRESHOLD { -velocity.y * 0.24 } else { 0.0 };
        }
        self.velocity.y == 0.0 && (target.y > self.position.y || self.supported(desktop))
    }

    fn slow_on_ground(&mut self, desktop: &Desktop) {
        let coasting = self.controls.map_or(self.active_roam(desktop).is_none(), |keys| keys.left == keys.right);
        if desktop.environment.gravity == Gravity::On && coasting {
            let speed = self.velocity.x;
            self.velocity.x = speed.signum() * (speed.abs() - GROUND_FRICTION * STEP.as_secs_f64()).max(0.0);
        }
    }

    fn deadline(&self, desktop: &Desktop) -> Option<Duration> {
        if !self.physics() {
            return None;
        }
        self.next_step.or_else(|| self.active_roam(desktop).map(|roam| roam.next))
    }

    /// Advance to a monotonic timestamp, returning the next animation or motion deadline.
    pub fn sample(&mut self, desktop: &Desktop, now: Duration) -> Option<Sample> {
        self.advance(desktop, now);
        self.frame(desktop, now, now)
    }

    fn advance(&mut self, desktop: &Desktop, now: Duration) {
        if !self.held() {
            // Cap catch-up after sleep without turning a future roaming decision into a physics tick.
            let earliest = now.saturating_sub(Duration::from_millis(250));
            while let Some(time) = self.deadline(desktop).filter(|time| *time <= now) {
                self.step(desktop, time.max(earliest));
            }
        }
    }

    fn frame(&self, desktop: &Desktop, now: Duration, earliest: Duration) -> Option<Sample> {
        let wake = if self.held() { Some(STEP) } else { self.deadline(desktop).map(|next| next.max(earliest).saturating_sub(now)) };
        // A short one-shot may finish before its farewell fade. Hold the last frame.
        let mut sample = match self.player.sample(now) {
            Some(sample) => sample,
            None if self.exiting() => Sample { image: self.player.clip.frames.last()?.image.clone(), opacity: 255, remaining: None },
            None => return None,
        };
        if let Some(exit) = &self.exit {
            exit.apply(now, &mut sample);
        }
        if let Some(wake) = wake {
            sample.remaining = Some(sample.remaining.map_or(wake, |frame| frame.min(wake)));
        }
        Some(sample)
    }
}
