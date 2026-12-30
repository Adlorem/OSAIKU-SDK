// SPDX-License-Identifier: MIT
// Copyright (c) 2026 ArtCraft Team and the PhotoCraft contributors

//! Synthetic bold after crates/text/src/embolden.rs: every point of the outline
//! moves outwards along the bisector of its two edges, so curves stay curves.
//! Works on the stream of segments. A segment waits until the next one tells
//! where its end point goes, and the first one waits until the contour closes.

use crate::Outline;

type Point = (f32, f32);

/// Control points of a segment, the end point last.
#[derive(Clone, Copy)]
struct Segment {
    from: Point,
    p: [Point; 3],
    n: usize,
}

impl Segment {
    fn before(&self, i: usize) -> Point {
        if i == 0 {
            self.from
        } else {
            self.p[i - 1]
        }
    }
}

pub(crate) struct Bold<'a> {
    out: &'a mut dyn Outline,
    /// Distance to move, positive to the right of the direction of travel.
    by: f32,
    last: Point,
    start: Point,
    first: Option<Segment>,
    /// Where the first segment ends after the move.
    opened: Point,
    waiting: Option<Segment>,
}

impl<'a> Bold<'a> {
    /// `area` is the signed area of the whole glyph, y pointing up.
    pub fn new(out: &'a mut dyn Outline, by: f32, area: f32) -> Self {
        Self {
            out,
            by: if area < 0.0 { -by } else { by },
            last: (0.0, 0.0),
            start: (0.0, 0.0),
            first: None,
            opened: (0.0, 0.0),
            waiting: None,
        }
    }

    fn segment<const N: usize>(&mut self, points: [Point; N]) {
        // Repeated points have no direction.
        if points.iter().all(|p| *p == self.last) {
            return;
        }
        let mut new = Segment {
            from: self.last,
            p: [(0.0, 0.0); 3],
            n: N,
        };
        new.p[..N].copy_from_slice(&points);
        self.last = points[N - 1];
        let Some(first) = self.first else {
            self.first = Some(new);
            return;
        };
        match self.waiting.replace(new) {
            Some(waiting) => {
                let end = self.end_of(&waiting, points[0]);
                self.send(&waiting, end);
            }
            None => {
                self.opened = self.end_of(&first, points[0]);
                self.out.move_to(self.opened);
            }
        }
    }

    /// Where the end of a segment goes when `next` follows it.
    fn end_of(&self, s: &Segment, next: Point) -> Point {
        moved(s.before(s.n - 1), s.p[s.n - 1], next, self.by)
    }

    fn send(&mut self, s: &Segment, end: Point) {
        let at = |i: usize| moved(s.before(i), s.p[i], s.p[i + 1], self.by);
        match s.n {
            1 => self.out.line_to(end),
            2 => self.out.quad_to(at(0), end),
            _ => self.out.cubic_to(at(0), at(1), end),
        }
    }
}

impl Outline for Bold<'_> {
    fn move_to(&mut self, to: Point) {
        self.close();
        self.start = to;
        self.last = to;
    }

    fn line_to(&mut self, to: Point) {
        self.segment([to]);
    }

    fn quad_to(&mut self, control: Point, to: Point) {
        self.segment([control, to]);
    }

    fn cubic_to(&mut self, first: Point, second: Point, to: Point) {
        self.segment([first, second, to]);
    }

    fn close(&mut self) {
        self.segment([self.start]);
        // A contour of a single segment covers nothing worth moving.
        if let (Some(first), Some(waiting)) = (self.first.take(), self.waiting.take()) {
            let end = self.end_of(&waiting, first.p[0]);
            self.send(&waiting, end);
            self.send(&first, self.opened);
            self.out.close();
        }
    }
}

/// Move `p` off its two edges by the distance `by`. Tips move at most twice
/// that far, and no further than the shorter edge is long.
fn moved(before: Point, p: Point, after: Point, by: f32) -> Point {
    let unit = |a: Point, b: Point| {
        let (x, y) = (b.0 - a.0, b.1 - a.1);
        let length = libm::hypotf(x, y);
        (length > 0.0).then(|| (x / length, y / length, length))
    };
    let (a, b) = match (unit(before, p), unit(p, after)) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) | (None, Some(a)) => (a, a),
        (None, None) => return p,
    };
    // Right of the direction of travel, 2 cos(half the turn) long.
    let side = (a.1 + b.1, -(a.0 + b.0));
    let length = libm::hypotf(side.0, side.1);
    if length < 1.0e-3 {
        return p;
    }
    let wide = by.abs();
    let far = (2.0 / length).min(2.0) * wide;
    let far = far.min(a.2.min(b.2).max(wide));
    let k = libm::copysignf(far, by) / length;
    (p.0 + side.0 * k, p.1 + side.1 * k)
}

/// Twice the signed area of an outline, straight between all of its points.
#[derive(Default)]
pub(crate) struct Area {
    pub sum: f32,
    start: Point,
    last: Point,
}

impl Area {
    fn add(&mut self, to: Point) {
        self.sum += self.last.0 * to.1 - to.0 * self.last.1;
        self.last = to;
    }
}

impl Outline for Area {
    fn move_to(&mut self, to: Point) {
        self.start = to;
        self.last = to;
    }

    fn line_to(&mut self, to: Point) {
        self.add(to);
    }

    fn quad_to(&mut self, control: Point, to: Point) {
        self.add(control);
        self.add(to);
    }

    fn cubic_to(&mut self, first: Point, second: Point, to: Point) {
        self.add(first);
        self.add(second);
        self.add(to);
    }

    fn close(&mut self) {
        self.add(self.start);
    }
}
