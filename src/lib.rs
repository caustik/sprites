//! A sprite is immutable artwork and timing. Each player has its own clock and pose.

#![forbid(unsafe_code)]

mod legacy;
mod motion;
mod roam;
mod shape;
mod sheet;
mod terrain;

pub use motion::{Action, Character, Controls, Crossing, Flight, Id, Network, Peer, Scene};
pub use terrain::{Desktop, Gravity, ScreenEdges, Window};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use shape::Shape;

/// The direction the character faces on screen.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub enum Facing {
    /// Toward decreasing screen x.
    Left,
    /// Toward increasing screen x.
    Right,
}

/// A requested pose. Each pack supplies its own artwork for these states.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub enum State {
    /// Base artwork and fallback for ordinary movement.
    Default,
    /// Standing still.
    Stand(Facing),
    /// Walking at a normal pace.
    Walk(Facing),
    /// Running, falling back to walking.
    Run(Facing),
    /// Travelling through the air.
    Fly(Facing),
    /// Optional jump pose.
    Jump(Facing),
    /// Optional final animation, played once.
    Destroy(Facing),
}

impl FromStr for State {
    type Err = anyhow::Error;

    fn from_str(name: &str) -> Result<Self> {
        use State::*;
        let normalized = name.to_ascii_uppercase().replace('-', "_");
        if normalized == "DEFAULT" {
            return Ok(Default);
        }
        let (action, direction) = match normalized.rsplit_once('_') {
            Some((action, "LEFT")) => (action, Facing::Left),
            Some((action, "RIGHT")) => (action, Facing::Right),
            _ => bail!("expected default or a directional state such as walk-right, got {name:?}"),
        };
        Ok(match action {
            "STAND" => Stand(direction),
            "WALK" => Walk(direction),
            "RUN" => Run(direction),
            "FLY" => Fly(direction),
            "JUMP" => Jump(direction),
            "DESTROY" => Destroy(direction),
            _ => bail!("unknown state {name:?}"),
        })
    }
}

struct Frame {
    image: Arc<RgbaImage>,
    shape: Arc<Shape>,
    end: Duration,
}

struct Clip {
    frames: Vec<Frame>,
    once: bool,
    walk_multiplier: f64,
}

impl Clip {
    fn duration(&self) -> Duration {
        self.frames.last().expect("decoded clips always contain a frame").end
    }

    fn frame(&self, elapsed: Duration) -> (&Frame, Option<Duration>) {
        let phase = elapsed.as_nanos() % self.duration().as_nanos();
        let index = self.frames.partition_point(|frame| frame.end.as_nanos() <= phase);
        let frame = &self.frames[index];
        let remaining = (self.once || self.frames.len() > 1).then(|| Duration::from_nanos((frame.end.as_nanos() - phase) as u64));
        (frame, remaining)
    }
}

// Pack capabilities are independent of the current instance's choices.
#[derive(Clone, Copy)]
struct Behavior {
    fixed: bool,
    ignore_windows: bool,
    ignore_sprites: bool,
    collector: bool,
    item: bool,
    fade: bool,
    mortal: bool,
    walk: bool,
    fly: bool,
    jump: bool,
}

#[derive(Clone)]
struct Spawn {
    sprite: Sprite,
    offset: (i32, i32),
    burst: bool,
}

/// A shared handle to an immutable decoded pack. Cloning never copies pixels.
#[derive(Clone)]
pub struct Sprite(Arc<Pack>);

/// Characters included with every copy of Sprites.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Original {
    /// The fox.
    Pip,
    /// The collectible star.
    Glint,
    /// The flying light.
    Wisp,
}

impl Original {
    /// The name shown in Sprite info.
    pub fn filename(self) -> &'static str {
        match self {
            Self::Pip => "Pip.spr",
            Self::Glint => "Glint.spr",
            Self::Wisp => "Wisp.spr",
        }
    }
}

/// Identity of a definition, independent of its artwork or the collection used to open it.
#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    /// An original character known to all desktops.
    Original(Original),
    /// Canonical path of a local .spr or .spi file.
    File(PathBuf),
    /// A definition in the application's bundled assets.
    Embedded(String),
}

/// A line of attribution supplied by a pack. Links are untrusted text.
#[derive(Debug, PartialEq, Eq)]
pub struct Credit {
    /// The author's description, if supplied.
    pub description: String,
    /// The original URL, if supplied.
    pub url: String,
}

struct Pack {
    clips: HashMap<State, Arc<Clip>>,
    keep_previous: HashSet<State>,
    badge: Option<Box<str>>,
    source: Option<Source>,
    collection: Option<Arc<str>>,
    credits: Vec<Credit>,
    behavior: Behavior,
    fixtures: Option<Arc<Shape>>,
    children: Vec<Spawn>,
}

impl Sprite {
    /// Definition used to load this sprite. Unnamed in-memory packs have no source.
    pub fn source(&self) -> Option<&Source> {
        self.0.source.as_ref()
    }

    /// Collection label at invitation time, including for spawned children.
    pub fn collection(&self) -> Option<&str> {
        self.0.collection.as_deref()
    }

    /// Pack-provided credits in their original order.
    pub fn credits(&self) -> &[Credit] {
        &self.0.credits
    }

    /// Optional portrait name for a view too small to show a complete pose.
    pub fn badge(&self) -> Option<&str> {
        self.0.badge.as_deref()
    }

    /// Size of the union of nontransparent pixels across all poses, in pixels.
    pub fn dimensions(&self) -> (u32, u32) {
        self.0.clips[&State::Default].frames[0].image.dimensions()
    }

    /// Start an independent player at time zero.
    pub fn play(&self, state: State) -> Player {
        let clip = self.0.resolve(state).unwrap_or_else(|| &self.0.clips[&State::Default]);
        Player { sprite: Arc::clone(&self.0), clip: Arc::clone(clip), started: Duration::ZERO, phase: Duration::ZERO }
    }

    fn animated_pose(&self) -> Option<&Arc<Clip>> {
        use Facing::{Left, Right};
        use State::{Fly, Stand, Walk};
        let poses = [Walk(Right), Walk(Left), Fly(Right), Fly(Left), Stand(Right), Stand(Left)];
        poses.iter().filter_map(|pose| self.0.clips.get(pose)).find(|clip| clip.frames.len() > 1)
    }

    /// Pick a looping, representative pose. Only that clip stays alive in a browser.
    pub fn preview(&self) -> Preview {
        Preview(Arc::clone(self.animated_pose().unwrap_or(&self.0.clips[&State::Default])))
    }

    /// A complete premultiplied still at native pixel size. Try the browser pose
    /// first, then the default artwork. Return None if neither fits the requested edge.
    pub fn thumbnail(&self, edge: u32) -> Option<RgbaImage> {
        self.animated_pose()
            .and_then(|clip| sheet::thumbnail(clip, edge))
            .or_else(|| sheet::thumbnail(&self.0.clips[&State::Default], edge))
    }
}

/// Native pixels and timing for a single pose, independent of the live scene.
pub struct Preview(Arc<Clip>);

impl Preview {
    /// Loop even a one-shot pose while its preview is visible.
    pub fn sample(&self, elapsed: Duration) -> Sample {
        let (frame, remaining) = self.0.frame(elapsed);
        Sample { image: Arc::clone(&frame.image), remaining: remaining.filter(|_| self.0.frames.len() > 1), opacity: 255 }
    }
}

impl Pack {
    fn resolve(&self, state: State) -> Option<&Arc<Clip>> {
        use State::*;
        if self.keep_previous.contains(&state) {
            return None;
        }
        self.clips.get(&state).or_else(|| match state {
            Run(side) => self.resolve(Walk(side)),
            Jump(_) | Destroy(_) => None,
            _ => self.clips.get(&Default),
        })
    }
}

/// Playback state for one instance, driven by elapsed time supplied by the caller.
pub struct Player {
    sprite: Arc<Pack>,
    clip: Arc<Clip>,
    started: Duration,
    // A visitor's current loop may predate this desktop's clock.
    phase: Duration,
}

/// A shared frame and the time left until the display needs attention.
pub struct Sample {
    /// Premultiplied RGBA, ready for compositing.
    pub image: Arc<RgbaImage>,
    /// Whole-frame opacity, independent of the shared pixels.
    pub opacity: u8,
    /// None for a still image that stays on screen indefinitely.
    pub remaining: Option<Duration>,
}

impl Player {
    /// Switch poses without restarting a continuing animation. Missing optional poses keep playing the previous clip.
    pub fn select(&mut self, requested: State, now: Duration) {
        if let Some(next) = self.sprite.resolve(requested)
            && !Arc::ptr_eq(&self.clip, next)
        {
            self.clip = Arc::clone(next);
            self.started = now;
            self.phase = Duration::ZERO;
        }
    }

    fn elapsed(&self, now: Duration) -> Duration {
        now.saturating_sub(self.started).saturating_add(self.phase)
    }

    fn frame(&self, now: Duration) -> Option<(&Frame, Option<Duration>)> {
        let clip = &self.clip;
        let elapsed = self.elapsed(now);
        if clip.once && elapsed >= clip.duration() {
            return None;
        }
        Some(clip.frame(elapsed))
    }

    fn shape(&self, now: Duration) -> (Arc<Shape>, Option<Duration>) {
        if let Some(fixtures) = &self.sprite.fixtures {
            return (Arc::clone(fixtures), None);
        }
        let (frame, remaining) = self.frame(now).unwrap_or_else(|| (self.clip.frames.last().unwrap(), None));
        (Arc::clone(&frame.shape), remaining.map(|delay| now + delay))
    }

    /// Sample on the same monotonic timeline as select. Returns None once a one-shot animation ends.
    pub fn sample(&self, now: Duration) -> Option<Sample> {
        let (frame, remaining) = self.frame(now)?;
        Some(Sample { image: Arc::clone(&frame.image), remaining, opacity: 255 })
    }
}
