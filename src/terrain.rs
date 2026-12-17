//! Geometry shared by every character on one desktop.

use anyhow::{Result, ensure};

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Point {
    pub x: f64,
    pub y: f64,
}

impl From<(i32, i32)> for Point {
    fn from((x, y): (i32, i32)) -> Self {
        Self { x: x.into(), y: y.into() }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Rect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Rect {
    pub fn clamp(self, point: Point) -> Point {
        Point { x: point.x.clamp(self.left, self.right), y: point.y.clamp(self.top, self.bottom) }
    }

    fn inset(mut self, size: Point) -> Self {
        self.right = (self.right - size.x).max(self.left);
        self.bottom = (self.bottom - size.y).max(self.top);
        self
    }

    fn distance_squared(self, point: Point) -> f64 {
        let nearest = self.clamp(point);
        (nearest.x - point.x).powi(2) + (nearest.y - point.y).powi(2)
    }
}

/// A top-level window in physical pixels. Covered edges have no effect on motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    /// Stable across moves and resizes.
    pub id: usize,
    /// Left, top, right and bottom, with exclusive right and bottom.
    pub bounds: [i32; 4],
    /// Maximized windows obscure lower edges without adding ledges of their own.
    pub solid: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

struct Edge {
    window: usize,
    side: Side,
    line: f64,
    start: f64,
    end: f64,
}

impl Edge {
    fn overlaps(&self, start: f64, length: f64) -> bool {
        start < self.end && start + length > self.start
    }

    // Test the span at the instant the approaching face crosses this edge.
    fn crossing(&self, from: Point, to: Point, size: Point) -> Option<(f64, f64)> {
        use Side::*;
        let (start, end, stop, along, slide, length) = match self.side {
            Left | Right => (from.x, to.x, self.line - if self.side == Left { size.x } else { 0.0 }, from.y, to.y - from.y, size.y),
            Top | Bottom => (from.y, to.y, self.line - if self.side == Top { size.y } else { 0.0 }, from.x, to.x - from.x, size.x),
        };
        let approaching = match self.side {
            Left | Top => start <= stop && end > stop,
            Right | Bottom => start >= stop && end < stop,
        };
        if !approaching {
            return None;
        }
        let time = (stop - start) / (end - start);
        let at = along + slide * time;
        let enters_corner = (at == self.end && slide < 0.0) || (at + length == self.start && slide > 0.0);
        (self.overlaps(at, length) || enters_corner).then_some((time, stop))
    }
}

/// The exposed part of a window edge that swept outwards between two snapshots.
pub(crate) struct MovingEdge {
    edge: Edge,
    destination: f64,
    slide: f64,
}

impl MovingEdge {
    pub fn push(&self, at: Point, size: Point, pass_sides: bool, target: &mut Point) {
        use Side::*;
        let edge = &self.edge;
        let (face, along, length) = match edge.side {
            Top => (at.y + size.y, at.x, size.x),
            Bottom => (at.y, at.x, size.x),
            Left | Right if pass_sides => return,
            Left => (at.x + size.x, at.y, size.y),
            Right => (at.x, at.y, size.y),
        };
        // Check overlap when the edge crosses the character, including diagonal moves.
        let travel = self.destination - edge.line;
        let hit = (face - edge.line) / travel;
        if !(0.0..1.0).contains(&hit) || !edge.overlaps(along - self.slide * hit, length) {
            return;
        }
        // Stop pushing as soon as the edge slides past the character.
        let until = if self.slide > 0.0 {
            (along + length - edge.start) / self.slide
        } else if self.slide < 0.0 {
            (along - edge.end) / self.slide
        } else {
            1.0
        };
        let line = if until >= 1.0 { self.destination } else { edge.line + travel * until };
        match edge.side {
            Top => target.y = target.y.min(line - size.y),
            Bottom => target.y = target.y.max(line),
            Left => target.x = target.x.min(line - size.x),
            Right => target.x = target.x.max(line),
        }
    }
}

/// The pull applied to moving characters across the desktop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Gravity {
    /// Pull down. Flying characters can hover.
    #[default]
    On,
    /// Coast freely after a throw.
    Off,
    /// Attract collidable characters to the pointer.
    Mouse,
}

/// What happens at an outer boundary of the connected displays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScreenEdges {
    /// Keep the whole character on screen.
    #[default]
    Bounce,
    /// Wrap left and right while keeping the floor and ceiling.
    WrapSides,
    /// Wrap on both axes.
    Wrap,
}

#[derive(Clone, Copy)]
pub(crate) struct Environment {
    pub gravity: Gravity,
    pub cursor: Option<Point>,
    pub edges: ScreenEdges,
    pub auto_move: bool,
}

impl Default for Environment {
    fn default() -> Self {
        Self { gravity: Gravity::default(), cursor: None, edges: ScreenEdges::default(), auto_move: true }
    }
}

/// The usable rectangles of the connected displays, including any negative origins.
pub struct Desktop {
    pub(crate) environment: Environment,
    areas: Vec<Rect>,
    windows: Vec<Window>,
    edges: Vec<Edge>,
}

impl Desktop {
    /// Each rectangle is `[left, top, right, bottom]` with exclusive right and bottom edges.
    pub fn new(areas: impl IntoIterator<Item = [i32; 4]>) -> Result<Self> {
        // Enumeration order can change without a physical display change.
        let mut areas: Vec<_> = areas.into_iter().collect();
        areas.sort_unstable();
        areas.dedup();
        let mut displays = Vec::new();
        for [left, top, right, bottom] in areas {
            ensure!(left < right && top < bottom, "empty display area");
            displays.push(Rect { left: left.into(), top: top.into(), right: right.into(), bottom: bottom.into() });
        }
        ensure!(!displays.is_empty(), "no displays available");
        Ok(Self { environment: Environment::default(), areas: displays, windows: Vec::new(), edges: Vec::new() })
    }

    // Join only seams the entire sprite can cross. A bounding box around all displays would
    // let a character fall into an invisible gap in an L-shaped layout.
    fn span(&self, position: Point, size: Point) -> Rect {
        let center = Point { x: position.x + size.x / 2.0, y: position.y + size.y / 2.0 };
        let mut area = *self.areas.iter().min_by(|a, b| a.distance_squared(center).total_cmp(&b.distance_squared(center))).unwrap();
        loop {
            let before = area;
            for other in &self.areas {
                if position.y >= other.top && position.y + size.y <= other.bottom && other.left <= area.right && other.right >= area.left {
                    area.left = area.left.min(other.left);
                    area.right = area.right.max(other.right);
                }
                if position.x >= other.left && position.x + size.x <= other.right && other.top <= area.bottom && other.bottom >= area.top {
                    area.top = area.top.min(other.top);
                    area.bottom = area.bottom.max(other.bottom);
                }
            }
            if area == before {
                break;
            }
        }
        area
    }

    pub(crate) fn limits(&self, position: Point, size: Point) -> Rect {
        self.span(position, size).inset(size)
    }

    pub(crate) fn same_displays(&self, other: &Self) -> bool {
        self.areas == other.areas
    }

    // While crossing an edge, ordinary contact corrections may leave part of the
    // canvas outside. A grab, a new display layout or a spawn always uses limits().
    pub(crate) fn travel_limits(&self, position: Point, size: Point) -> Rect {
        let mut bounds = self.limits(position, size);
        if self.environment.edges != ScreenEdges::Bounce {
            bounds.left -= size.x;
            bounds.right += size.x;
        }
        if self.environment.edges == ScreenEdges::Wrap {
            bounds.top -= size.y;
            bounds.bottom += size.y;
        }
        bounds
    }

    // Translate the whole path, including the overshoot. Use the connected
    // span at the start of the step, even if the sprite finished in a gap.
    pub(crate) fn wrap_offset(&self, from: Point, to: Point, size: Point) -> Option<Point> {
        let bounds = self.travel_limits(from, size);
        let offset = |start, end, low, high| {
            if end <= low && end < start {
                high - low
            } else if end >= high && end > start {
                low - high
            } else {
                0.0
            }
        };
        let x = offset(from.x, to.x, bounds.left, bounds.right);
        let y = if self.environment.edges == ScreenEdges::Wrap { offset(from.y, to.y, bounds.top, bounds.bottom) } else { 0.0 };
        (x != 0.0 || y != 0.0).then_some(Point { x, y })
    }

    /// Supply a snapshot in front-to-back order. Clip once here, outside the physics loop.
    pub fn with_windows(mut self, windows: Vec<Window>) -> Self {
        self.edges.clear();
        let mut spans = Vec::new();
        for (index, window) in windows.iter().enumerate() {
            let [l, t, r, b] = window.bounds;
            if !window.solid || l >= r || t >= b {
                continue;
            }
            use Side::*;
            for (side, line, start, end) in [(Top, t, l, r), (Bottom, b, l, r), (Left, l, t, b), (Right, r, t, b)] {
                // Test the outermost pixel inside this window, even at a shared border.
                let pixel = if matches!(side, Bottom | Right) { line - 1 } else { line };
                spans.push((start, end));
                for cover in &windows[..index] {
                    let [l, t, r, b] = cover.bounds;
                    let (near, far, lo, hi) = if matches!(side, Top | Bottom) { (t, b, l, r) } else { (l, r, t, b) };
                    if pixel < near || pixel >= far || lo >= hi {
                        continue;
                    }
                    // Subtract an occluder. A cover in the middle leaves two usable fragments.
                    let mut i = 0;
                    while i < spans.len() {
                        let (a, b) = spans[i];
                        if b <= lo || a >= hi {
                            i += 1;
                            continue;
                        }
                        spans.swap_remove(i);
                        if a < lo {
                            spans.push((a, lo));
                        }
                        if hi < b {
                            spans.push((hi, b));
                        }
                    }
                    if spans.is_empty() {
                        break;
                    }
                }
                self.edges.extend(spans.drain(..).map(|(a, b)| Edge {
                    window: window.id,
                    side,
                    line: line.into(),
                    start: a.into(),
                    end: b.into(),
                }));
            }
        }
        self.windows = windows;
        self
    }

    pub(crate) fn supports(&self, at: Point, size: Point) -> bool {
        let feet = at.y + size.y;
        if self.environment.edges == ScreenEdges::Wrap {
            let span = self.span(at, size);
            if feet <= span.top || feet >= span.bottom {
                return false;
            }
        }
        self.edges.iter().any(|edge| edge.side == Side::Top && edge.line == feet && edge.overlaps(at.x, size.x))
    }

    // Match only continuously visible spans. Opening, uncovering or maximizing a window
    // must never be mistaken for a physical sweep through the desktop.
    pub(crate) fn moving_edges(&self, previous: &Self) -> Vec<MovingEdge> {
        let mut moves = Vec::new();
        if self.windows == previous.windows {
            return moves;
        }
        for window in self.windows.iter().filter(|w| w.solid) {
            let Some(old) = previous.windows.iter().find(|w| w.id == window.id && w.solid) else {
                continue;
            };
            if window.bounds == old.bounds {
                continue;
            }
            for edge in self.edges.iter().filter(|e| e.window == window.id) {
                use Side::*;
                let axis = if matches!(edge.side, Top | Bottom) { 0 } else { 1 };
                let slide = f64::from(window.bounds[axis]) - f64::from(old.bounds[axis]);
                for from in previous.edges.iter().filter(|e| e.window == window.id && e.side == edge.side) {
                    let outward = match edge.side {
                        Top | Left => edge.line < from.line,
                        Bottom | Right => edge.line > from.line,
                    };
                    let start = from.start.max(edge.start - slide);
                    let end = from.end.min(edge.end - slide);
                    if outward && start < end {
                        moves.push(MovingEdge { edge: Edge { start, end, ..*from }, destination: edge.line, slide });
                    }
                }
            }
        }
        moves
    }

    // Only a crossing from outside is solid. Opening a window around a character cannot trap it.
    pub(crate) fn sweep(&self, from: Point, target: Point, size: Point, ignore_windows: bool, pass_sides: bool) -> Point {
        use Side::*;
        let span = self.span(from, size);
        let bounds = span.inset(size);
        let mut to = match self.environment.edges {
            ScreenEdges::Bounce => bounds.clamp(target),
            ScreenEdges::WrapSides => Point { x: target.x, y: target.y.clamp(bounds.top, bounds.bottom) },
            ScreenEdges::Wrap => target,
        };
        if ignore_windows || self.edges.is_empty() {
            return to;
        }
        // After the first impact only tangential movement remains. It can hit one more face.
        let mut start = from;
        for _ in 0..2 {
            let mut x_hit = (1.0, to.x);
            let mut y_hit = (1.0, to.y);
            for edge in &self.edges {
                let wall = matches!(edge.side, Left | Right);
                // A flush window edge must let a wrapping character enter.
                if wall {
                    if pass_sides || (self.environment.edges != ScreenEdges::Bounce && (edge.line <= span.left || edge.line >= span.right))
                    {
                        continue;
                    }
                } else if self.environment.edges == ScreenEdges::Wrap && (edge.line <= span.top || edge.line >= span.bottom) {
                    continue;
                }
                let nearest = if wall { &mut x_hit } else { &mut y_hit };
                if let Some(hit) = edge.crossing(start, to, size)
                    && hit.0 < nearest.0
                {
                    *nearest = hit;
                }
            }
            let earliest = x_hit.0.min(y_hit.0);
            if earliest == 1.0 {
                break;
            }
            start.x += (to.x - start.x) * earliest;
            start.y += (to.y - start.y) * earliest;
            if x_hit.0 == earliest {
                start.x = x_hit.1;
                to.x = x_hit.1;
            }
            if y_hit.0 == earliest {
                start.y = y_hit.1;
                to.y = y_hit.1;
            }
            if start == to {
                break;
            }
        }
        to
    }
}
