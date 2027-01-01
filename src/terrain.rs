//! Geometry shared by every character on one desktop.

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::Shape;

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

// A position along an edge plus any pixels outside it. No desktop coordinates leave the machine.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Passage {
    pub direction: [i8; 2],
    fraction: [f64; 2],
    extra: [f64; 2],
}

impl Passage {
    pub fn direction(offset: Point) -> [i8; 2] {
        // The local wrap offset points against the direction of travel.
        [offset.x, offset.y].map(|n| (n < 0.0) as i8 - (n > 0.0) as i8)
    }

    pub fn valid(&self) -> bool {
        self.direction != [0, 0]
            && (0..2).all(|i| {
                let (p, extra) = (self.fraction[i], self.extra[i]);
                if extra == 0.0 {
                    return self.direction[i] == 0 && (0.0..=1.0).contains(&p);
                }
                // A diagonal throw can hang over the other edge before it crosses it.
                let side = if extra < 0.0 { 1 } else { -1 };
                let edge = if extra < 0.0 { 0.0 } else { 1.0 };
                extra.abs() <= 128.0 && p == edge && (self.direction[i] == 0 || self.direction[i] == side)
            })
    }

    // The leading pixel must cross the edge during this step.
    pub fn crosses(&self, size: Point, travel: [f64; 2]) -> bool {
        [size.x, size.y].into_iter().enumerate().all(|(i, extent)| {
            let direction = f64::from(self.direction[i]);
            if direction == 0.0 {
                return self.extra[i].abs() <= extent + 0.001;
            }
            let distance = -direction * self.extra[i] - extent;
            distance >= -0.001 && distance <= direction * travel[i] + 0.001
        })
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

    fn canvas(size: Point) -> Self {
        Self { left: 0.0, top: 0.0, right: size.x, bottom: size.y }
    }

    pub fn size(self) -> Point {
        Point { x: self.right - self.left, y: self.bottom - self.top }
    }

    // Legal canvas origins when the local collision bounds must fit inside this area.
    fn inset(self, bounds: Rect) -> Self {
        let left = self.left - bounds.left;
        let top = self.top - bounds.top;
        Self { left, top, right: (self.right - bounds.right).max(left), bottom: (self.bottom - bounds.bottom).max(top) }
    }

    fn distance_squared(self, point: Point) -> f64 {
        let nearest = self.clamp(point);
        (nearest.x - point.x).powi(2) + (nearest.y - point.y).powi(2)
    }
}

// Terrain uses the pack's fixed rectangles, never its animated silhouette.
// Open edges still wait for the whole canvas to leave the display.
#[derive(Clone, Copy)]
pub(crate) struct Collider<'a> {
    canvas: Point,
    pub bounds: Rect,
    parts: &'a [Rect],
}

impl<'a> Collider<'a> {
    pub fn new(canvas: Point, fixtures: Option<&'a Shape>) -> Self {
        let bounds = fixtures.and_then(|shape| shape.bounds).unwrap_or_else(|| Rect::canvas(canvas));
        Self { canvas, bounds, parts: fixtures.map_or(&[], |shape| &shape.parts) }
    }

    fn parts(&self) -> &[Rect] {
        if self.parts.is_empty() { std::slice::from_ref(&self.bounds) } else { self.parts }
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

#[derive(PartialEq)]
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

    // At an open boundary the whole body must fit on the approaching side
    // of the wall. Otherwise a visitor bounces back before it can enter.
    fn has_room(&self, span: Rect, size: Point) -> bool {
        match self.side {
            Side::Left => self.line - size.x >= span.left && self.line < span.right,
            Side::Right => self.line + size.x <= span.right && self.line > span.left,
            Side::Top => self.line - size.y >= span.top && self.line < span.bottom,
            Side::Bottom => self.line + size.y <= span.bottom && self.line > span.top,
        }
    }

    // Offset of the face approaching this edge, then the start and length along it.
    fn face(&self, part: Rect) -> (f64, f64, f64) {
        match self.side {
            Side::Left => (part.right, part.top, part.bottom - part.top),
            Side::Right => (part.left, part.top, part.bottom - part.top),
            Side::Top => (part.bottom, part.left, part.right - part.left),
            Side::Bottom => (part.top, part.left, part.right - part.left),
        }
    }

    fn supports(&self, at: Point, body: Collider<'_>) -> bool {
        self.side == Side::Top
            && body.parts().iter().any(|part| self.line == at.y + part.bottom && self.overlaps(at.x + part.left, part.right - part.left))
    }

    // Test the span at the instant the approaching face crosses this edge.
    fn crossing(&self, from: Point, to: Point, part: Rect) -> Option<(f64, f64)> {
        use Side::*;
        let (face, offset, length) = self.face(part);
        let stop = self.line - face;
        let (start, end, along, slide) = match self.side {
            Left | Right => (from.x, to.x, from.y + offset, to.y - from.y),
            Top | Bottom => (from.y, to.y, from.x + offset, to.x - from.x),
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
    pub fn push(&self, at: Point, body: Collider<'_>, pass_sides: bool, target: &mut Point) {
        if pass_sides && matches!(self.edge.side, Side::Left | Side::Right) {
            return;
        }
        for &part in body.parts() {
            self.push_part(at, part, target);
        }
    }

    fn push_part(&self, at: Point, part: Rect, target: &mut Point) {
        use Side::*;
        let edge = &self.edge;
        let (offset, start, length) = edge.face(part);
        let (face, along) = match edge.side {
            Top | Bottom => (at.y + offset, at.x + start),
            Left | Right => (at.x + offset, at.y + start),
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
        let stop = line - offset;
        match edge.side {
            Top => target.y = target.y.min(stop),
            Bottom => target.y = target.y.max(stop),
            Left => target.x = target.x.min(stop),
            Right => target.x = target.x.max(stop),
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
    /// Bounce at the outer edges of the connected displays.
    #[default]
    Bounce,
    /// Wrap left and right. Online, keep a floor but allow throws up and drops below it.
    WrapSides,
    /// Wrap on both axes.
    Wrap,
}

#[derive(Clone, Copy)]
pub(crate) struct Environment {
    pub gravity: Gravity,
    pub cursor: Option<Point>,
    pub edges: ScreenEdges,
    pub online: bool,
    pub auto_move: bool,
}

impl Default for Environment {
    fn default() -> Self {
        Self { gravity: Gravity::default(), cursor: None, edges: ScreenEdges::default(), online: false, auto_move: true }
    }
}

/// The usable rectangles of the connected displays, including any negative origins.
pub struct Desktop {
    pub(crate) environment: Environment,
    areas: Vec<Rect>,
    taskbars: Vec<(f64, Edge)>,
    windows: Vec<Window>,
    edges: Vec<Edge>,
}

impl Desktop {
    /// Each rectangle is `[left, top, right, bottom]` with exclusive right and bottom edges.
    pub fn new(areas: impl IntoIterator<Item = [i32; 4]>) -> Result<Self> {
        Self::from_displays(areas.into_iter().map(|area| (area, area[3])))
    }

    /// Pair each display rectangle with the bottom of its work area.
    /// A reserved strip adds a ledge without shortening the display.
    pub fn from_displays(displays: impl IntoIterator<Item = ([i32; 4], i32)>) -> Result<Self> {
        // Enumeration order can change without a physical display change.
        let mut displays: Vec<_> = displays.into_iter().collect();
        displays.sort_unstable();
        displays.dedup();
        let mut areas = Vec::new();
        let mut taskbars = Vec::new();
        for ([left, top, right, bottom], work_bottom) in displays {
            ensure!(left < right && top < work_bottom && work_bottom <= bottom, "empty display area");
            let area = Rect { left: left.into(), top: top.into(), right: right.into(), bottom: bottom.into() };
            if work_bottom < bottom {
                let edge = Edge { window: 0, side: Side::Top, line: work_bottom.into(), start: area.left, end: area.right };
                taskbars.push((area.bottom, edge));
            }
            areas.push(area);
        }
        ensure!(!areas.is_empty(), "no displays available");
        Ok(Self { environment: Environment::default(), areas, taskbars, windows: Vec::new(), edges: Vec::new() })
    }

    // Join only seams the entire sprite can cross. A bounding box around all displays would
    // let a character fall into an invisible gap in an L-shaped layout.
    pub(crate) fn span(&self, origin: Point, body: Collider<'_>) -> Rect {
        let position = Point { x: origin.x + body.bounds.left, y: origin.y + body.bounds.top };
        let size = body.bounds.size();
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

    pub(crate) fn limits(&self, position: Point, body: Collider<'_>) -> Rect {
        self.span(position, body).inset(body.bounds)
    }

    pub(crate) fn drag_position(&self, target: Point, body: Collider<'_>, fixed: bool) -> Point {
        let bounds = if fixed { self.limits(target, body) } else { self.open_limits(target, body, 1.0) };
        bounds.clamp(target)
    }

    pub(crate) fn same_displays(&self, other: &Self) -> bool {
        self.areas == other.areas && self.taskbars == other.taskbars
    }

    fn vertical_exits(&self) -> bool {
        self.environment.edges == ScreenEdges::Wrap || (self.environment.online && self.environment.edges == ScreenEdges::WrapSides)
    }

    pub(crate) fn travel_limits(&self, position: Point, body: Collider<'_>) -> Rect {
        self.open_limits(position, body, 0.0)
    }

    // A drag keeps the grabbed pixel on screen. Free travel can clear the edge.
    fn open_limits(&self, position: Point, body: Collider<'_>, visible: f64) -> Rect {
        let span = self.span(position, body);
        let mut bounds = span.inset(body.bounds);
        if self.environment.edges == ScreenEdges::Bounce {
            return bounds;
        }
        let size = body.canvas;
        let canvas = span.inset(Rect::canvas(size));
        bounds.left = canvas.left - size.x + visible;
        bounds.right = canvas.right + size.x - visible;
        if self.vertical_exits() {
            bounds.top = canvas.top - size.y + visible;
            bounds.bottom = canvas.bottom + size.y - visible;
        }
        bounds
    }

    // Translate the whole path, including the overshoot. Use the connected
    // span at the start of the step, even if the sprite finished in a gap.
    pub(crate) fn wrap_offset(&self, from: Point, to: Point, body: Collider<'_>) -> Option<Point> {
        let bounds = self.travel_limits(from, body);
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
        let y = if self.vertical_exits() { offset(from.y, to.y, bounds.top, bounds.bottom) } else { 0.0 };
        (x != 0.0 || y != 0.0).then_some(Point { x, y })
    }

    pub(crate) fn passage(&self, from: Point, body: Collider<'_>, offset: Point) -> Passage {
        let bounds = self.span(from, body).inset(Rect::canvas(body.canvas));
        let split = |p: f64, low: f64, high: f64| {
            let fraction = if p < low {
                0.0
            } else if p > high {
                1.0
            } else if high > low {
                (p - low) / (high - low)
            } else {
                0.5
            };
            (fraction, p - p.clamp(low, high))
        };
        let (x, dx) = split(from.x + offset.x, bounds.left, bounds.right);
        let (y, dy) = split(from.y + offset.y, bounds.top, bounds.bottom);
        Passage { direction: Passage::direction(offset), fraction: [x, y], extra: [dx, dy] }
    }

    // Only the position along the edge is proportional. Artwork and travel stay in pixels.
    pub(crate) fn arrival(&self, passage: Passage, size: Point) -> Option<Point> {
        let [dx, dy] = passage.direction;
        // Both online modes accept visitors on all four edges.
        if self.environment.edges == ScreenEdges::Bounce {
            return None;
        }
        let edge = |r: &Rect| {
            if dx > 0 {
                r.left
            } else if dx < 0 {
                -r.right
            } else if dy > 0 {
                r.top
            } else {
                -r.bottom
            }
        };
        let area = self
            .areas
            .iter()
            .filter(|r| r.right - r.left >= size.x && r.bottom - r.top >= size.y)
            .min_by(|a, b| edge(a).total_cmp(&edge(b)))?;
        let dst = area.inset(Rect::canvas(size));
        Some(Point {
            x: dst.left + (dst.right - dst.left) * passage.fraction[0] + passage.extra[0],
            y: dst.top + (dst.bottom - dst.top) * passage.fraction[1] + passage.extra[1],
        })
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

    fn surfaces(&self, ignore_windows: bool) -> impl Iterator<Item = &Edge> {
        let windows = if ignore_windows { &[][..] } else { &self.edges };
        let taskbars = if self.environment.edges == ScreenEdges::Wrap { &[][..] } else { &self.taskbars };
        windows.iter().chain(taskbars.iter().map(|(_, edge)| edge))
    }

    // Only the outermost display can supply the floor. A taskbar on a shared
    // seam is still a ledge, with another local display beneath it.
    fn taskbar(&self, span: Rect, x: f64, body: Collider<'_>) -> Option<&Edge> {
        self.taskbars.iter().find_map(|(bottom, edge)| {
            (*bottom == span.bottom && body.parts().iter().any(|part| edge.overlaps(x + part.left, part.right - part.left))).then_some(edge)
        })
    }

    pub(crate) fn on_floor(&self, at: Point, body: Collider<'_>) -> bool {
        if self.environment.edges == ScreenEdges::Wrap {
            return false;
        }
        let span = self.span(at, body);
        let bottom = at.y + body.bounds.bottom == span.bottom;
        match self.taskbar(span, at.x, body) {
            Some(edge) => edge.supports(at, body) || (bottom && !self.vertical_exits()),
            None => bottom,
        }
    }

    pub(crate) fn supports(&self, at: Point, body: Collider<'_>) -> bool {
        let span = self.vertical_exits().then(|| self.span(at, body));
        self.surfaces(false).any(|edge| edge.supports(at, body) && span.is_none_or(|area| edge.has_room(area, body.bounds.size())))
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
    pub(crate) fn sweep(&self, from: Point, target: Point, body: Collider<'_>, ignore_windows: bool, pass_sides: bool) -> Point {
        use Side::*;
        let size = body.bounds.size();
        let span = self.span(from, body);
        let bounds = span.inset(body.bounds);
        let edges = self.environment.edges;
        let vertical = self.vertical_exits();
        let taskbar = self.taskbar(span, from.x, body);
        let work = Rect { bottom: taskbar.map_or(span.bottom, |edge| edge.line), ..span };
        let mut to = match edges {
            ScreenEdges::Bounce => bounds.clamp(target),
            ScreenEdges::WrapSides if !vertical => Point { x: target.x, y: target.y.clamp(bounds.top, bounds.bottom) },
            // With no taskbar, the screen edge itself catches ordinary falls.
            ScreenEdges::WrapSides if taskbar.is_none() && from.y <= bounds.bottom => Point { x: target.x, y: target.y.min(bounds.bottom) },
            _ => target,
        };
        if (ignore_windows || self.edges.is_empty()) && self.taskbars.is_empty() {
            return to;
        }
        // After the first impact only tangential movement remains. It can hit one more face.
        let mut start = from;
        for _ in 0..2 {
            let mut x_hit = (1.0, to.x);
            let mut y_hit = (1.0, to.y);
            for edge in self.surfaces(ignore_windows) {
                let wall = matches!(edge.side, Left | Right);
                let open = if wall { edges != ScreenEdges::Bounce } else { vertical };
                // The taskbar strip is not extra clearance under a near-maximized window.
                let room = if edge.side == Bottom { work } else { span };
                if (wall && pass_sides) || (open && !edge.has_room(room, size)) {
                    continue;
                }
                let nearest = if wall { &mut x_hit } else { &mut y_hit };
                for &part in body.parts() {
                    if let Some(hit) = edge.crossing(start, to, part)
                        && hit.0 < nearest.0
                    {
                        *nearest = hit;
                    }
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
