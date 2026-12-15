//! The arrangement of the displays that are on: where the logical extent of each one lies in the global space.
//!
//! A configuration is checked as a whole before any of it is applied ([`check`]): every display that stays on has an
//! extent, lies in the range the output protocols can carry, and covers no point another display covers (there is no
//! mirroring, so two displays showing the same area would be two views of one place). A display that comes back to a
//! place another display has taken meanwhile goes beside the others instead ([`free_place`]). What was on a display
//! that went away keeps its place relative to the display's top-left corner ([`relocate`]), and a point that no display
//! covers any more is brought onto the nearest one ([`reachable_point`]). A display dragged in the arrangement comes to
//! rest beside another, touching it ([`snap`]).

use std::fmt;

/// The largest distance from the origin an edge of a display may lie at, in points: positions travel as 32-bit
/// integers in the output protocols.
pub const COORDINATE_LIMIT: f64 = i32::MAX as f64;

/// An area of the global logical space in points: its top-left corner and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Area {
        Area { x, y, w, h }
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    /// Whether the two areas share any point that is not on an edge: displays may touch, not overlap.
    pub fn overlaps(&self, other: &Area) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    pub fn contains(&self, (x, y): (f64, f64)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// The point of the area nearest to `p`, at least one point inside its right and bottom edges, as the pointer
    /// stays.
    fn nearest(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (
            x.clamp(self.x, (self.right() - 1.0).max(self.x)),
            y.clamp(self.y, (self.bottom() - 1.0).max(self.y)),
        )
    }
}

/// Why an arrangement cannot be applied. Indices are positions in the list that was checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrangementError {
    /// No display would be on.
    Nothing,
    /// A display would have no area, or one that is not a finite size.
    Empty(usize),
    /// A display would lie beyond [`COORDINATE_LIMIT`].
    OutOfRange(usize),
    /// Two displays would cover the same points.
    Overlap(usize, usize),
}

impl fmt::Display for ArrangementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArrangementError::Nothing => write!(f, "at least one display must stay on"),
            ArrangementError::Empty(i) => write!(f, "display {i} would have no area"),
            ArrangementError::OutOfRange(i) => {
                write!(f, "display {i} would lie beyond the coordinate range")
            }
            ArrangementError::Overlap(a, b) => write!(f, "displays {a} and {b} would overlap"),
        }
    }
}

impl std::error::Error for ArrangementError {}

/// Check the areas of every display that would be on, as a whole: at least one, each with a finite area inside the
/// coordinate range, and no two overlapping. The first problem found is returned.
pub fn check(areas: &[Area]) -> Result<(), ArrangementError> {
    if areas.is_empty() {
        return Err(ArrangementError::Nothing);
    }
    for (i, a) in areas.iter().enumerate() {
        let finite = [a.x, a.y, a.w, a.h].iter().all(|v| v.is_finite());
        if !finite || a.w <= 0.0 || a.h <= 0.0 {
            return Err(ArrangementError::Empty(i));
        }
        let in_range = |v: f64| v.abs() <= COORDINATE_LIMIT;
        if ![a.x, a.y, a.right(), a.bottom()].into_iter().all(in_range) {
            return Err(ArrangementError::OutOfRange(i));
        }
    }
    for (i, a) in areas.iter().enumerate() {
        if let Some(j) = areas[i + 1..].iter().position(|b| a.overlaps(b)) {
            return Err(ArrangementError::Overlap(i, i + 1 + j));
        }
    }
    Ok(())
}

/// Where a display that wants `wanted` goes among `others`: its own place when that overlaps none of them, else right
/// of all of them with its top level with the highest of them. The result never overlaps any of `others`.
pub fn free_place(others: &[Area], wanted: Area) -> (f64, f64) {
    if !others.iter().any(|o| o.overlaps(&wanted)) {
        return (wanted.x, wanted.y);
    }
    let right = others.iter().map(Area::right).fold(f64::MIN, f64::max);
    let top = others.iter().map(|o| o.y).fold(f64::MAX, f64::min);
    (right, top)
}

/// `frame` moved from the display at `from` to the display at `to`, keeping its distance from the top-left corner.
/// Fitting it into the new display's usable area is the caller's.
pub fn relocate(frame: Area, from: Area, to: Area) -> Area {
    Area::new(
        to.x + (frame.x - from.x),
        to.y + (frame.y - from.y),
        frame.w,
        frame.h,
    )
}

/// `p` when a display covers it, else the nearest point of the nearest display; `None` without displays.
pub fn reachable_point(areas: &[Area], p: (f64, f64)) -> Option<(f64, f64)> {
    if areas.iter().any(|a| a.contains(p)) {
        return Some(p);
    }
    let distance = |a: &Area| {
        let (x, y) = a.nearest(p);
        (x - p.0).hypot(y - p.1)
    };
    areas
        .iter()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .map(|a| a.nearest(p))
}

/// The least length, in points, that a display put beside another shares with it along their common edge, so the
/// pointer can always cross from one to the other; a shorter display shares its whole length.
pub const SHARED_EDGE: f64 = 64.0;

/// Where a display dragged to `wanted` comes to rest among `others`, as the arrangement of the displays settings sets
/// it: touching one of them along an edge they share for at least [`SHARED_EDGE`], overlapping none, at the place of
/// that kind nearest `wanted`. Along the shared edge it lines up with the other display's start, end or centre when
/// one of them is within `align_within` points. Without others it stays at `wanted`. The result is in whole points.
pub fn snap(others: &[Area], wanted: Area, align_within: f64) -> (f64, f64) {
    if others.is_empty() {
        return (wanted.x.round(), wanted.y.round());
    }
    let mut best: Option<((f64, f64), f64)> = None;
    for o in others {
        let across_y = along(wanted.y, wanted.h, o.y, o.h, align_within);
        let across_x = along(wanted.x, wanted.w, o.x, o.w, align_within);
        let places = [
            (o.right(), across_y),
            (o.x - wanted.w, across_y),
            (across_x, o.y - wanted.h),
            (across_x, o.bottom()),
        ];
        for (x, y) in places {
            let (x, y) = (x.round(), y.round());
            let placed = Area::new(x, y, wanted.w, wanted.h);
            if others.iter().any(|other| other.overlaps(&placed)) {
                continue;
            }
            let distance = (x - wanted.x).hypot(y - wanted.y);
            if best.is_none_or(|(_, d)| distance < d) {
                best = Some(((x, y), distance));
            }
        }
    }
    best.map_or_else(|| free_place(others, wanted), |(place, _)| place)
}

/// The start of a span `len` long that wants to start at `start`, beside a span from `other` `other_len` long: lined
/// up with the other's start, end or centre when one is within `within`, and sharing at least [`SHARED_EDGE`] with it.
fn along(start: f64, len: f64, other: f64, other_len: f64, within: f64) -> f64 {
    let lined_up = [
        other,
        other + other_len - len,
        other + (other_len - len) / 2.0,
    ]
    .into_iter()
    .map(|p| (p, (p - start).abs()))
    .filter(|(_, d)| *d <= within)
    .min_by(|a, b| a.1.total_cmp(&b.1))
    .map_or(start, |(p, _)| p);
    let shared = SHARED_EDGE.min(len).min(other_len);
    lined_up.clamp(other - len + shared, other + other_len - shared)
}
